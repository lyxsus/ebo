"""Private, synthetic, single-host qualification of the ebo-remote CLI.

Run with python -m conformance.compare_remote target/debug/ebo-remote.
Only loopback listeners are used. Every TLS identity lives in a temporary
directory and is destroyed when the test exits. Requires OpenSSL 3.
"""

import argparse
import contextlib
import hashlib
import json
from pathlib import Path
import secrets
import socket
import ssl
import struct
import subprocess
import tempfile
import time

PROTOCOL = "ebo/remote/1"
LIMIT = 2 << 20
DEFAULT = {"milliseconds": 15_000, "bytes": 128 << 20}
FUNCTION = """...std::prelude.
pub walk(n) = if(n == 0, 42, walk(n - 1)).
pub bad(n) = 1 / n.
"""
DIAMOND = (
    "shared = 42. left = shared + 2. right = shared * shared. result = left + right."
)


def document(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False))
    return path


def read(path):
    return json.loads(path.read_bytes())


def check(command, **kw):
    return subprocess.run(command, check=True, capture_output=True, timeout=60, **kw)


def certs(root):
    def openssl(*args):
        return check(["openssl", *args], cwd=root)

    openssl(
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-days",
        "1",
        "-subj",
        "/CN=Ebo synthetic test CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    )
    for role in ["coordinator", "observer", "stranger", "worker1", "worker2"]:
        openssl(
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-subj",
            f"/CN={role}",
            "-keyout",
            role + ".key",
            "-out",
            role + ".csr",
        )
        ext = "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n"
        if role.startswith("worker"):
            ext += "extendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n"
        else:
            ext += "extendedKeyUsage=clientAuth\n"
        (root / "extensions").write_text(ext)
        openssl(
            "x509",
            "-req",
            "-in",
            role + ".csr",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            "extensions",
            "-out",
            role + ".pem",
        )


def identity(root, role):
    return {
        "ca": str(root / "ca.pem"),
        "certificate": str(root / (role + ".pem")),
        "key": str(root / (role + ".key")),
    }


def program(path, entry, target):
    return {
        "source": str(path),
        "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        "entry": entry,
        "target": target,
    }


@contextlib.contextmanager
def server(binary, root, artifact, number, *, launcher=None, **options):
    role = f"worker{number}"
    config = {
        "listen": "127.0.0.1:0",
        "tls": identity(root, role),
        "controller": str(root / "coordinator.pem"),
        "observers": [str(root / "observer.pem")],
        "program": artifact,
        "worker_id": number,
        "budget": DEFAULT,
        "capacity": 4,
        "diagnostic": True,
        "allow_terminate": True,
        **options,
    }
    path = document(root / f"{role}.json", config)
    with subprocess.Popen(
        [launcher, "app", "remote", "serve", path]
        if launcher
        else [binary, "serve", path],
        # Isolate the supervisor and its own evaluators for controlled
        # Linux signal tests, including systems without /proc/.../children.
        start_new_session=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as child:
        try:
            import selectors

            with selectors.DefaultSelector() as ready:
                ready.register(child.stdout, selectors.EVENT_READ)
                assert ready.select(30), "worker did not listen"
                address = child.stdout.readline().strip()
            if not address:
                raise RuntimeError(child.stderr.read(1024))
            assert address.startswith("127.0.0.1:")
            endpoint = {
                "address": address,
                "server_name": "localhost",
                "certificate": str(root / f"{role}.pem"),
            }
            yield endpoint, child
        finally:
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()


def configuration(root, artifact, peers, mode="progress", **options):
    return {
        "workers": peers,
        "tls": identity(root, "coordinator"),
        "program": artifact,
        "budget": DEFAULT,
        "mode": mode,
        **options,
    }


def request(root, endpoint, message, role="coordinator", version=PROTOCOL):
    tls = ssl.create_default_context(cafile=str(root / "ca.pem"))
    tls.minimum_version = ssl.TLSVersion.TLSv1_3
    tls.set_alpn_protocols(["ebo-remote/1"])
    if role:
        tls.load_cert_chain(root / (role + ".pem"), root / (role + ".key"))
    address, port = endpoint["address"].rsplit(":", 1)
    with socket.create_connection((address, int(port)), timeout=5) as conn:
        with tls.wrap_socket(conn, server_hostname="localhost") as stream:
            assert stream.selected_alpn_protocol() == "ebo-remote/1"
            data = json.dumps({"version": version, "message": message}).encode()
            stream.sendall(struct.pack("!I", len(data)) + data)

            def take(n):
                buf = bytearray()
                while len(buf) < n:
                    part = stream.recv(n - len(buf))
                    if not part:
                        raise EOFError("closed connection")
                    buf.extend(part)
                return buf

            (size,) = struct.unpack("!I", take(4))
            assert 0 < size <= LIMIT
            result = json.loads(take(size))
            assert result["version"] == PROTOCOL
            return result["message"]


def assignment(hello, args, run=None):
    run = list(secrets.token_bytes(16)) if run is None else run
    return {
        "op": "submit",
        "job": {
            "id": {"run": run, "task": 1, "attempt": 1},
            "identity": {
                "run": run,
                "program": list(hello["program"]),
                "runtime": list(hello["runtime"]),
                "input": list(secrets.token_bytes(32)),
            },
            "boot": list(hello["boot"]),
            "mode": "progress",
            "budget": DEFAULT,
            "args": args,
        },
    }


def status(root, endpoint, ticket):
    return request(root, endpoint, {"op": "poll", "ticket": ticket})


def wait_for(fn, pred, timeout=20):
    end = time.monotonic() + timeout
    while True:
        value = fn()
        if pred(value):
            return value
        if time.monotonic() > end:
            raise TimeoutError("timed out waiting for an authenticated result")
        time.sleep(0.01)


def assert_closed(fn):
    try:
        fn()
    except (ssl.SSLError, OSError, EOFError):
        return
    raise AssertionError("expected connection rejection")


def assert_refused(binary, *args):
    outcome = subprocess.run([binary, *args], capture_output=True, timeout=45)
    assert outcome.returncode != 0 and not outcome.stdout, outcome.stdout[:120]
    return outcome.stderr.decode()


def run(binary, root, config, name, args):
    c = document(root / f"{name}.json", config)
    a = document(root / f"{name}.args", args)
    directory = root / name
    result = json.loads(check([binary, "run", c, a, directory]).stdout)
    path = directory / "events.ndjson"
    if config["mode"] == "off":
        assert not path.exists()
        return result, []
    assert not path.stat().st_mode & 0o077
    raw = path.read_bytes()
    for marker in (
        b"private-marker",
        b"source",
        b"certificate",
        b"password",
        b"localhost",
        b"requestHash",
    ):
        assert marker not in raw, marker
    events = [json.loads(line) for line in raw.splitlines()]
    assert events and len({bytes(e["identity"]["run"]) for e in events}) == 1
    routes = {e["key"]["task_id"]: e["assigned"] for e in events if "assigned" in e}
    assert routes and all(
        e["kind"] == "remote"
        and e["phase"] == "waiting"
        and e["producer"]["worker_id"] is None
        for e in events
        if "assigned" in e
    )
    assert all(
        e["producer"] == routes[e["key"]["task_id"]]
        for e in events
        if e["producer"]["worker_id"] is not None
    )
    replay = json.loads(check([binary, "replay", path]).stdout)
    assert replay["tasks"] and not replay["incomplete"], "missing lifecycle event"
    reverse = root / f"{name}.reverse"
    reverse.write_bytes(b"".join(reversed(raw.splitlines(keepends=True))) + raw)
    assert json.loads(check([binary, "replay", reverse]).stdout) == replay
    accepted = next(
        row for row in events if row["kind"] == "remote" and row["phase"] == "accepted"
    )
    other = dict(
        accepted,
        key=dict(accepted["key"], attempt_id=2),
        sequence=max(e["sequence"] for e in events) + 1,
    )
    forged = root / f"{name}.conflicting"
    forged.write_bytes(raw + json.dumps(other).encode() + b"\n")
    assert_refused(binary, "replay", forged)
    assert_refused(binary, "canonical", forged)
    return result, events


def permissions(binary, root, endpoint):
    hello = request(root, endpoint, {"op": "hello"})
    assert hello["reply"] == "hello" and hello["max_message"] == LIMIT
    for identity_name in [None, "stranger"]:
        assert_closed(
            lambda: request(root, endpoint, {"op": "hello"}, role=identity_name)
        )
    assert_closed(
        lambda: request(root, endpoint, {"op": "hello"}, version="ebo/remote/999")
    )
    submit = assignment(hello, [12])
    assert request(root, endpoint, submit, role="observer")["reason"] == "unauthorized"
    first = request(root, endpoint, submit)
    assert first["reply"] == "admitted"
    ticket = first["ticket"]
    assert request(root, endpoint, submit) == first
    submit["job"]["args"] = [11]
    assert request(root, endpoint, submit)["reason"] == "conflict"
    for message in [
        {"op": "poll", "ticket": ticket},
        {"op": "cancel", "boot": hello["boot"], "id": ticket["id"]},
        {"op": "release", "ticket": ticket},
    ]:
        assert (
            request(root, endpoint, message, role="observer")["reason"]
            == "unauthorized"
        )
    state = wait_for(
        lambda: status(root, endpoint, ticket),
        lambda r: r["state"]["phase"] != "running",
    )
    assert state["state"] == {"phase": "complete", "value": 42}
    assert state["last"] > 1 and not state["incomplete"]
    config = document(
        root / "observer.json",
        {
            "worker": endpoint,
            "tls": identity(root, "observer"),
        },
    )
    ticket_file = document(root / "ticket.json", ticket)
    first = json.loads(check([binary, "events", config, ticket_file, "0"]).stdout)
    assert first["frames"] and first["frames"][0]["sequence"] == 1
    n = len(first["frames"])
    second = json.loads(
        check([binary, "events", config, ticket_file, str(n - 1)]).stdout
    )
    assert second["frames"][0] == first["frames"][-1]
    snapshot = json.loads(check([binary, "snapshot", config, ticket_file]).stdout)
    assert snapshot["ticket"] == ticket and snapshot["through"] == state["last"]
    assert not snapshot["incomplete"]
    assert any(row["phase"] == "completed" for row in snapshot["frames"])
    assert (
        request(
            root,
            endpoint,
            {"op": "events", "ticket": ticket, "after": state["last"] + 1},
            role="observer",
        )["reason"]
        == "invalid"
    )
    forged = json.loads(json.dumps(ticket))
    forged["worker"]["worker_epoch"] += 1
    assert status(root, endpoint, forged)["reason"] == "stale"
    assert (
        request(root, endpoint, {"op": "release", "ticket": ticket})["reply"]
        == "released"
    )
    assert request(root, endpoint, submit)["reason"] == "stale"
    denied = assignment(hello, [0])
    denied["job"]["budget"] = {**DEFAULT, "bytes": DEFAULT["bytes"] + 1}
    assert request(root, endpoint, denied)["reason"] == "unauthorized"
    for field in ["program", "runtime"]:
        other = assignment(hello, [1])
        other["job"]["identity"][field][0] ^= 1
        assert request(root, endpoint, other)["reason"] == "incompatible"
    stale = assignment(hello, [1])
    stale["job"]["boot"][0] ^= 1
    assert request(root, endpoint, stale)["reason"] == "stale"
    revoked = assignment(hello, [42])
    assert request(
        root,
        endpoint,
        {"op": "cancel", "id": revoked["job"]["id"], "boot": hello["boot"]},
    )["stopped"]
    assert request(root, endpoint, revoked)["reason"] == "stale"
    denied = assignment(hello, [1.25])
    assert request(root, endpoint, denied)["reason"] == "invalid"
    print(
        "TLS, roles, grants, identity, epoch, duplicate submit and cursor replay passed."
    )


def timing(binary, root):
    source = root / "map.ebo"
    source.write_text("...std::prelude. pub double(xs) = map(x => x * 2, xs).")
    artifact = program(source, "function", "double")
    data = list(range(64))
    with server(binary, root, artifact, 1) as (endpoint, _):
        for mode in ("lifecycle", "progress", "diagnostic"):
            answer, events = run(
                binary,
                root,
                configuration(root, artifact, [endpoint], mode),
                "map-" + mode,
                [data],
            )
            assert answer == [2 * n for n in data]
            maps = [e for e in events if e["kind"] == "native_map"]
            assert maps[-1]["work"] == {
                "certainty": "exact",
                "unit": "map_items",
                "accepted": 64,
                "total": 64,
            }
            assert maps[-1]["phase"] == "completed"
            assert sum(e["phase"] == "accepted" for e in events) == 1
            partial = [e["work"]["accepted"] for e in maps if e["phase"] == "running"]
            children = [
                e
                for e in events
                if e["phase"] == "completed" and e["parent"] == maps[-1]["key"]
            ]
            direct = sum(e["kind"] == "call" for e in children)
            compiled = [
                e["work"]["accepted"]
                for e in children
                if e["kind"] == "native" and e.get("backend") == "cranelift"
            ]
            assert direct + sum(compiled) == len(data)
            # The JIT can accept a suffix in a single operation. Do not
            # require per-item progress updates that did not happen.
            assert partial == (
                [] if mode == "lifecycle" else list(range(8, min(direct + 1, 64), 8))
            )
            measured = {
                "admission",
                "receipt",
                "reconstruction",
                "compilation",
                "verification",
                "transfer",
            }
            stages = {e["kind"] for e in events if e["kind"] in measured}
            assert stages == (measured if mode == "diagnostic" else set())
            worker = [e for e in events if e["producer"]["worker_id"] == 1]
            assert worker
            window = worker[0]["alignment"]
            assert window["lower_ns"] <= window["upper_ns"]
            assert all(e["alignment"] == window for e in worker)
            assert all(
                "alignment" not in e
                for e in events
                if e["producer"]["worker_id"] is None
            )
            for stage in stages:
                spans = [e for e in events if e["kind"] == stage]
                assert [e["phase"] for e in spans] == ["started", "completed"]
                assert spans[-1]["elapsed_ns"] >= spans[0]["elapsed_ns"]
                if stage == "receipt":
                    assert spans[-1]["launch_ns"] >= 0
            assert all(
                e["work"]["certainty"] == "unknown"
                for e in events
                if e["kind"] == "evaluation"
            )
            forged = root / "forged-route.ndjson"
            forged.write_text(
                json.dumps(dict(worker[0], assigned=worker[0]["producer"])) + "\n"
            )
            assert_refused(binary, "replay", forged)
            invalid = dict(worker[0], alignment={"lower_ns": 700, "upper_ns": 1})
            altered = root / "wrong-window.ndjson"
            altered.write_text(json.dumps(invalid) + "\n")
            assert_refused(binary, "replay", altered)
    print(
        "Measured supervisor launch, admission, reconstruction, compilation, verification, transfer and receipt. Exact map totals and unknown invocation totals preserved."
    )


def compare(binary, root):
    certs(root)
    timing(binary, root)
    source = root / "private-marker.ebo"
    source.write_text(FUNCTION)
    artifact = program(source, "function", "walk")
    with server(binary, root, artifact, 1) as (endpoint, _):
        permissions(binary, root, endpoint)
        results = []
        for mode in ["off", "lifecycle", "progress", "diagnostic"]:
            config = configuration(root, artifact, [endpoint], mode)
            result, events = run(binary, root, config, mode, [12])
            results.append(result)
            if mode != "off":
                assert sum(e["phase"] == "accepted" for e in events) == 1
                assert any(
                    e["kind"] == "call" and e["producer"]["worker_id"] == 1
                    for e in events
                )
                assert all(e["work"]["certainty"] == "unknown" for e in events)
        assert results == [42] * 4
        for mutate in [
            {"program": dict(artifact, target="bad")},
            {"workers": [dict(endpoint, certificate=str(root / "worker2.pem"))]},
            {"tls": identity(root, "observer")},
            {"budget": dict(DEFAULT, bytes=DEFAULT["bytes"] + 1)},
        ]:
            config = configuration(root, artifact, [endpoint]) | mutate
            c = document(root / "refused.json", config)
            assert_refused(
                binary, "run", c, root / "off.args", root / secrets.token_hex(8)
            )
        print(
            "All four modes matched 42. Wrong pin, observer, budget and entry refused."
        )
    with server(binary, root, artifact, 1, diagnostic=False) as (endpoint, _):
        job = assignment(request(root, endpoint, {"op": "hello"}), [5])
        job["job"]["mode"] = "diagnostic"
        assert request(root, endpoint, job)["reason"] == "unauthorized"
    artifact = program(source, "function", "bad")
    with server(binary, root, artifact, 1) as (endpoint, _):
        config = configuration(root, artifact, [endpoint])
        c = document(root / "failure.json", config)
        a = document(root / "failure.args", [0])
        message = assert_refused(binary, "run", c, a, root / "failure")
        assert "zero" in message.lower(), message
        events = (root / "failure/events.ndjson").read_text()
        assert "zero" not in events and "private-marker" not in events
        assert '"phase":"failed"' in events and '"phase":"accepted"' not in events
        print("Independent failure diagnostic retained only for caller.")
    source.write_text(DIAMOND)
    artifact = program(source, "plan", "result")
    with (
        server(binary, root, artifact, 1) as (first, _),
        server(binary, root, artifact, 2) as (second, _),
    ):
        config = configuration(root, artifact, [first, second])
        result, frames = run(binary, root, config, "diamond", [])
        assert result == 1808
        assert {e["producer"]["worker_id"] for e in frames} == {None, 1, 2}
        accepted = [f["key"]["task_id"] for f in frames if f["phase"] == "accepted"]
        assert len(set(accepted)) == len(accepted) == 4
        final = next(
            e for e in frames if e["kind"] == "scheduled" and e["key"]["task_id"] == 4
        )
        assert [d["task_id"] for d in final["dependencies"]] == [2, 3]
        print(
            "Two local TLS workers matched the diamond reference 1808 with four accepted tasks."
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        compare(options.binary.resolve(), Path(directory).resolve())
