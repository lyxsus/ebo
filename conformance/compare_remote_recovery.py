"""Fault injection for the bounded remote executor on one Linux host.

Test signals only target the supervisor's own newly launched evaluator.
Use a fresh temp directory, ephemeral TLS identities and synthetic programs.
"""

import argparse
import contextlib
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

from .compare_remote import (
    assignment,
    assert_refused,
    certs,
    check,
    configuration,
    document,
    program,
    request,
    run,
    server,
    status,
    wait_for,
)

WORK = """...std::prelude.
...std::collections.
...std::text.
pub work(n) = {
    step(a, i) = if(matchesRegex("sample-23", "^[a-z]+-[0-9]+$"), a + 1, a).
    iterate(0, n, step)
}.
"""
MAP = "...std::prelude. pub double(xs) = map(x => x * 2, xs)."


def frames(path):
    if not path.is_file():
        return []
    return [
        json.loads(line)
        for line in path.read_bytes().splitlines(keepends=True)
        if line.endswith(b"\n")
    ]


def evaluator(worker, binary):
    """Return only a child of this fixture's live supervisor, never a name match."""
    if worker.poll() is not None or os.getpgid(worker.pid) != worker.pid:
        return None
    for item in Path("/proc").iterdir():
        if not item.name.isdigit() or int(item.name) == worker.pid:
            continue
        pid = int(item.name)
        try:
            # The fixture owns this fresh session. Only inspect executable
            # and command metadata after checking group and direct parent.
            if os.getpgid(pid) != worker.pid or os.getsid(pid) != worker.pid:
                continue
            if (
                int((item / "stat").read_text().rsplit(")", 1)[1].split()[1])
                != worker.pid
            ):
                continue
            if (item / "exe").resolve() != binary:
                continue
            args = (item / "cmdline").read_bytes().split(b"\0")
            if len(args) > 1 and args[1] == b"evaluate-stdio":
                return pid
        except (OSError, ValueError, IndexError):
            continue
    return None


@contextlib.contextmanager
def freeze(worker, binary):
    pid = wait_for(lambda: evaluator(worker, binary), bool, timeout=12)
    handle = os.pidfd_open(pid)
    try:
        assert evaluator(worker, binary) == pid
        signal.pidfd_send_signal(handle, signal.SIGSTOP)
        yield handle
    finally:
        with contextlib.suppress(ProcessLookupError):
            signal.pidfd_send_signal(handle, signal.SIGCONT)
        os.close(handle)


@contextlib.contextmanager
def invoke(cmd):
    with subprocess.Popen(
        cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE
    ) as process:
        try:
            yield process
        finally:
            if process.poll() is None:
                process.kill()
            process.communicate(timeout=15)


def command(binary, root, config, name, args):
    path = document(root / (name + ".config"), config)
    inputs = document(root / (name + ".args"), args)
    return [binary, "run", path, inputs, root / name]


def cancellation(binary, root, artifact):
    with server(binary, root, artifact, 1) as (endpoint, worker):
        config = configuration(root, artifact, [endpoint])
        cmd = command(binary, root, config, "cancel", [500000])
        with invoke(cmd) as process:
            with freeze(worker, binary):
                before = time.monotonic()
                stopped = json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout)
                elapsed = time.monotonic() - before
                assert stopped["status"] == "stopped" and stopped["attempts"] == 1
                # A paused evaluator cannot cooperate. Only this host policy
                # permits termination, and only after the grace period.
                assert elapsed >= 0.20
                assert evaluator(worker, binary) is None
            out, err = process.communicate(timeout=20)
            assert not out and process.returncode and b"cancel" in err
        assert_refused(binary, "resume", *cmd[2:])
        log = frames(cmd[4] / "events.ndjson")
        assert not any(event["phase"] == "accepted" for event in log)
        phases = [e["phase"] for e in log if e["kind"] == "cancellation"]
        assert phases == ["cancel_requested", "acknowledged", "stopped"], phases
        print(
            "Persisted cancellation, delayed termination and late resume refusal passed."
        )

        cmd = command(binary, root, config, "shared", [20000])
        with invoke(cmd) as process:
            with freeze(worker, binary):
                lease = json.loads(check([binary, "retain", cmd[2], cmd[4]]).stdout)[
                    "consumer"
                ]
                assert (
                    json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout)[
                        "status"
                    ]
                    == "retained"
                )
                assert evaluator(worker, binary) is not None
            stdout, stderr = process.communicate(timeout=25)
            assert not stdout and process.returncode and b"consumer cancelled" in stderr
        assert_refused(binary, "result", cmd[2], cmd[4], "owner")
        assert (
            json.loads(check([binary, "result", cmd[2], cmd[4], lease]).stdout) == 20000
        )
        assert (
            json.loads(check([binary, "cancel", cmd[2], cmd[4], lease]).stdout)[
                "status"
            ]
            == "completed"
        )
        print(
            "A second authorized consumer retained the checked result. Completion won a late cancel."
        )

    with server(binary, root, artifact, 1, allow_terminate=False) as (endpoint, worker):
        config = configuration(root, artifact, [endpoint])
        cmd = command(binary, root, config, "pending", [100000])
        with invoke(cmd) as process:
            with freeze(worker, binary):
                result = json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout)
                assert (
                    result["status"] == "unconfirmed"
                    and evaluator(worker, binary) is not None
                )
            process.communicate(timeout=20)
            assert process.returncode
            final = wait_for(
                lambda: json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout),
                lambda r: r["status"] == "stopped",
            )
            assert final["unconfirmed"] == 0
        print(
            "An uninterruptible child remained unconfirmed until the host observed termination."
        )


def network(binary, root, artifact):
    with server(binary, root, artifact, 1) as (endpoint, worker):
        hello = request(root, endpoint, {"op": "hello"})
        message = assignment(hello, [500000])
        ticket = request(root, endpoint, message)["ticket"]
        first = wait_for(
            lambda: request(
                root,
                endpoint,
                {"op": "events", "ticket": ticket, "after": 0},
                role="observer",
            ),
            lambda p: p.get("frames"),
        )
        assert status(root, endpoint, ticket)["state"]["phase"] == "running"
        assert any(e["phase"] == "started" for e in first["frames"])
        # Resume from a prefix after dropping the subscriber socket.
        again = request(
            root,
            endpoint,
            {"op": "events", "ticket": ticket, "after": 0},
            role="observer",
        )
        assert first["frames"] == again["frames"][: len(first["frames"])]
        done = wait_for(
            lambda: status(root, endpoint, ticket),
            lambda p: p["state"]["phase"] != "running",
        )
        assert done["state"] == {"phase": "complete", "value": 500000}
        assert done["incomplete"] and 256 < done["last"] <= 4096
        events = {"op": "events", "ticket": ticket, "after": 0}
        default = request(root, endpoint, events, role="observer")["frames"]
        assert len(default) == 16
        for bad_limit in (0, 257):
            rejected = request(
                root, endpoint, events | {"limit": bad_limit}, role="observer"
            )
            assert rejected["reason"] == "invalid"
        cursor = 0
        while cursor < done["last"]:
            page = request(
                root,
                endpoint,
                events | {"after": cursor, "limit": 256},
                role="observer",
            )
            batch = page["frames"]
            assert page["last"] == done["last"] and page["incomplete"]
            assert 0 < len(batch) <= 256
            if not cursor:
                assert batch[:16] == default and len(batch) > len(default)
            assert [f["sequence"] for f in batch] == list(
                range(cursor + 1, cursor + len(batch) + 1)
            )
            cursor += len(batch)
        assert cursor == done["last"]
        snapshot = request(
            root, endpoint, {"op": "snapshot", "ticket": ticket}, role="observer"
        )
        assert snapshot["incomplete"] and len(snapshot["frames"]) <= 256
        assert snapshot["through"] >= done["last"]
        assert any(e["phase"] == "completed" for e in snapshot["frames"])
        assert (
            request(root, endpoint, {"op": "release", "ticket": ticket})["reply"]
            == "released"
        )
        print(
            "Live before reply, reconnect, bounded retention and explicit incomplete coverage passed."
        )

        with server(binary, root, artifact, 2) as (other, _):
            cfg = configuration(root, artifact, [endpoint, other], retries=1)
            cmd = command(binary, root, cfg, "retry", [100000])
            with invoke(cmd) as process:
                with freeze(worker, binary) as handle:
                    signal.pidfd_send_signal(handle, signal.SIGKILL)
                stdout, stderr = process.communicate(timeout=45)
                assert not process.returncode, stderr[:180]
                assert json.loads(stdout) == 100000
            log = frames(cmd[4] / "events.ndjson")
            lost = [e for e in log if e["kind"] == "remote" and e["phase"] == "lost"]
            accepted = [e for e in log if e["phase"] == "accepted"]
            assert len(lost) == len(accepted) == 1
            assert accepted[0]["retry_of"] == [lost[0]["key"]]
            assert accepted[0]["key"]["attempt_id"] == 2
            assert any(e["producer"]["worker_id"] == 2 for e in log)
            print(
                "Killed evaluator retried on the second host process. One logical receipt accepted."
            )


def reclaim(binary, root, artifact):
    """An abandoned ticket may be released only by its controller and boot."""
    with server(binary, root, artifact, 1) as (endpoint, worker):
        hello = request(root, endpoint, {"op": "hello"})
        original = assignment(hello, [500000])
        cleanup = {
            "op": "reclaim",
            "boot": hello["boot"],
            "run": original["job"]["id"]["run"],
            "through": [[1, 1]],
        }

        def count(expected):
            assert request(root, endpoint, cleanup) == {
                "reply": "reclaimed",
                "released": expected,
            }

        def finish(ticket, expected):
            row = wait_for(
                lambda: status(root, endpoint, ticket),
                lambda x: x["state"]["phase"] != "running",
            )
            assert row["state"] == {"phase": "complete", "value": expected}

        first = request(root, endpoint, original)["ticket"]
        with freeze(worker, binary):
            count(0)
            assert status(root, endpoint, first)["state"]["phase"] == "running"
        finish(first, 500000)
        assert (
            request(root, endpoint, cleanup, role="observer")["reason"]
            == "unauthorized"
        )
        stale = list(hello["boot"])
        stale[0] ^= 1
        assert request(root, endpoint, cleanup | {"boot": stale})["reason"] == "stale"
        for bad in ([], [[1, 0]], [[1, 5]], [[257, 1]], [[1, 1], [1, 2]]):
            assert (
                request(root, endpoint, cleanup | {"through": bad})["reason"]
                == "invalid"
            )

        retry = json.loads(json.dumps(original))
        retry["job"]["id"]["attempt"] = 2
        later = request(root, endpoint, retry)["ticket"]
        finish(later, 500000)
        other = request(root, endpoint, assignment(hello, [11]))["ticket"]
        finish(other, 11)
        count(1)
        count(0)
        assert request(root, endpoint, original)["reason"] == "stale"
        assert status(root, endpoint, first)["reason"] == "stale"
        finish(later, 500000)
        finish(other, 11)
        for ticket in (later, other):
            reply = request(root, endpoint, {"op": "release", "ticket": ticket})
            assert reply["reply"] == "released"
    print("Reclamation respected authority, boot, run, attempt and live work.")


def repeated_restart(binary, root):
    """Cross the 12-slot limit on a single supervisor without waiting for expiry."""
    source = root / "restart-many.ebo"
    size = 8
    source.write_text(
        "x0 = 1. " + " ".join(f"x{i} = x{i - 1} + 1." for i in range(1, size))
    )
    artifact = program(source, "plan", f"x{size - 1}")
    with server(binary, root, artifact, 1) as (endpoint, _):
        boot = request(root, endpoint, {"op": "hello"})["boot"]
        cfg = configuration(root, artifact, [endpoint], retries=2)
        for i in range(16):
            cmd = command(binary, root, cfg, f"restart-{i}", [])
            folder = cmd[4]
            with invoke(cmd) as coordinator:
                # At least one task is durably checked and the next has
                # been admitted. Its observer can disappear before release.
                wait_for(
                    lambda: frames(folder / "events.ndjson"),
                    lambda rows: sum("assigned" in row for row in rows) >= 2,
                )
                assert coordinator.poll() is None
                coordinator.kill()
                coordinator.communicate(timeout=10)
            before = json.loads((folder / "checkpoint").read_bytes()[32:])
            reused = len(before["accepted"])
            assert 0 < reused < size
            assert json.loads(check([binary, "resume", *cmd[2:]]).stdout) == size
            rows = frames(folder / "events-01.ndjson")
            receipts = [
                row
                for row in rows
                if row["kind"] == "remote" and row["phase"] in ("accepted", "replayed")
            ]
            assert len(receipts) == len({r["key"]["task_id"] for r in receipts}) == size
            assert sum(r["phase"] == "replayed" for r in receipts) == reused
            assert not any(r.get("reason") == "capacity" for r in rows)
            # No old terminal ticket should still be consuming a slot.
            probe = {
                "op": "reclaim",
                "boot": boot,
                "run": before["identity"]["run"],
                "through": [[int(t), n] for t, n in before["issued"].items()],
            }
            assert request(root, endpoint, probe) == {
                "reply": "reclaimed",
                "released": 0,
            }
        assert request(root, endpoint, {"op": "hello"})["boot"] == boot
    print(
        "16 interrupted runs recovered on one supervisor with 128 unique task receipts."
    )


def restore(binary, root):
    source = root / "chain.ebo"
    count = 14
    code = "n0 = 1. " + " ".join(f"n{i} = n{i - 1} + 1." for i in range(1, count))
    source.write_text(code)
    artifact = program(source, "plan", f"n{count - 1}")
    with server(binary, root, artifact, 1) as (endpoint, _):
        cfg = configuration(root, artifact, [endpoint], retries=2)
        cmd = command(binary, root, cfg, "crashed", [])
        folder = cmd[4]
        with invoke(cmd) as coordinator:
            before = wait_for(
                lambda: frames(folder / "events.ndjson"),
                lambda rows: any(r["phase"] == "accepted" for r in rows),
            )
            assert coordinator.poll() is None
            coordinator.kill()
            coordinator.communicate(timeout=10)
        checkpoint = folder / "checkpoint"
        assert not checkpoint.stat().st_mode & 0o077
        assert not folder.stat().st_mode & 0o077
        old = checkpoint.read_bytes()
        state = json.loads(old[32:])
        assert 0 < len(state["accepted"]) < count
        assert state["identity"] == before[0]["identity"]
        # A changed program, grant, input or corrupted checkpoint may not
        # turn previously received data into trusted results.
        temp_args = document(root / "different.args", [1])
        assert_refused(binary, "resume", cmd[2], temp_args, folder)
        for update in [
            {"program": dict(artifact, target="n1")},
            {
                "tls": dict(
                    cfg["tls"],
                    certificate=str(root / "observer.pem"),
                    key=str(root / "observer.key"),
                )
            },
            {"workers": [dict(endpoint, certificate=str(root / "worker2.pem"))]},
        ]:
            other = document(root / "different.cfg", cfg | update)
            assert_refused(binary, "resume", other, cmd[3], folder)
        # A valid pin with a failed TLS server-name check must not consume
        # the next interval or leave behind a misleading replay file.
        unreachable = document(
            root / "offline.cfg",
            cfg | {"workers": [dict(endpoint, server_name="not-a-worker.invalid")]},
        )
        assert_refused(binary, "resume", unreachable, cmd[3], folder)
        assert not (folder / "events-01.ndjson").exists()
        assert checkpoint.read_bytes() == old
        checkpoint.write_bytes(old[:-1] + bytes([old[-1] ^ 1]))
        assert_refused(binary, "resume", *cmd[2:])
        checkpoint.write_bytes(old)
        result = json.loads(check([binary, "resume", *cmd[2:]]).stdout)
        assert result == count
        resumed = frames(folder / "events-01.ndjson")
        assert all(r["identity"] == state["identity"] for r in resumed)
        assert {
            r["producer"]["worker_epoch"]
            for r in resumed
            if r["producer"]["worker_id"] is None
        } == {1}
        accepted = [r for r in resumed if r["phase"] == "accepted"]
        replayed = [
            r for r in resumed if r["phase"] == "replayed" and r["kind"] == "remote"
        ]
        if state["pending"]:
            assert any(e["kind"] == "coverage" for e in resumed)
        assert len(replayed) == len(state["accepted"]), (
            len(replayed),
            len(state["accepted"]),
        )
        assert len(accepted) + len(replayed) == count
        assert len({r["key"]["task_id"] for r in accepted + replayed}) == count
        assert json.loads(check([binary, "resume", *cmd[2:]]).stdout) == count
        final = frames(folder / "events-02.ndjson")
        assert not any(
            r["producer"]["worker_id"] is not None or r["phase"] == "accepted"
            for r in final
        )
        assert (
            sum(r["phase"] == "replayed" and r["kind"] == "remote" for r in final)
            == count
        )
        assert_refused(binary, "result", cmd[2], folder, "unauthorized")
        assert_refused(binary, "cancel", cmd[2], folder, "unauthorized")
        # Reverse interval arrival and duplicate the final segment. Replay
        # has to prefer the coordinator epoch over the old higher sequence.
        chunks = [
            folder / name
            for name in ("events.ndjson", "events-01.ndjson", "events-02.ndjson")
        ]
        pieces = [
            b"".join(
                row
                for row in part.read_bytes().splitlines(keepends=True)
                if row.endswith(b"\n")
            )
            for part in chunks
        ]
        merged = root / "merged.ndjson"

        def reduce_history(parts):
            merged.write_bytes(b"".join(parts))
            return json.loads(check([binary, "replay", merged]).stdout)

        projected = reduce_history(pieces)
        assert projected == reduce_history([pieces[2], pieces[1], pieces[0], pieces[2]])
        assert (
            len(
                [
                    r
                    for r in projected["tasks"]
                    if r["kind"] == "remote" and r["phase"] == "replayed"
                ]
            )
            == count
        )
        assert (
            json.loads(check([binary, "result", cmd[2], folder, "owner"]).stdout)
            == count
        )
        print(
            f"Recovered {len(replayed)} verified receipts, issued {len(accepted)} missing tasks. Second resume dispatched zero."
        )
    # No worker, source, credentials or private run state needed for replay.
    source.unlink()
    check([binary, "canonical", folder / "events-02.ndjson"])
    check([binary, "replay", folder / "events-02.ndjson"])


def partition(binary, root, artifact):
    with server(binary, root, artifact, 1) as (endpoint, worker):
        cfg = configuration(root, artifact, [endpoint])
        cmd = command(binary, root, cfg, "partition", [20000])
        with invoke(cmd) as process:
            with freeze(worker, binary):
                worker.terminate()
                worker.wait(timeout=5)
                result = json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout)
                assert result["status"] == "unconfirmed"
            out, _ = process.communicate(timeout=20)
            assert process.returncode != 0 and not out
        assert_refused(binary, "resume", *cmd[2:])
        assert not any(
            r["phase"] == "accepted" for r in frames(cmd[4] / "events.ndjson")
        )
    with server(binary, root, artifact, 1) as (new, _):
        # A fresh boot cannot assert that an old process stopped.
        newcfg = document(root / "new.config", configuration(root, artifact, [new]))
        result = json.loads(check([binary, "cancel", newcfg, cmd[4]]).stdout)
        assert result["status"] == "unconfirmed"
    print(
        "Lost supervisor and stale boot left termination unconfirmed with no accepted receipt."
    )


@contextlib.contextmanager
def impaired(endpoint):
    """Delay or interrupt only the encrypted loopback stream of this test.

    The relay never terminates TLS and has no access to a certificate or key.
    """
    import socket
    import selectors
    import threading

    host, port = endpoint["address"].rsplit(":", 1)
    assert host == "127.0.0.1"
    down = threading.Event()
    closed = threading.Event()
    with socket.create_server(("127.0.0.1", 0)) as listener:
        listener.settimeout(0.05)

        def forward(client):
            with client, contextlib.suppress(OSError):
                if down.is_set():
                    return
                with socket.create_connection((host, int(port)), timeout=2) as worker:
                    with selectors.DefaultSelector() as selector:
                        selector.register(client, selectors.EVENT_READ, worker)
                        selector.register(worker, selectors.EVENT_READ, client)
                        while not down.is_set() and not closed.is_set():
                            for key, _ in selector.select(0.02):
                                buf = key.fileobj.recv(65536)
                                if not buf:
                                    return
                                time.sleep(0.002)
                                if down.is_set():
                                    return
                                key.data.sendall(buf)

        def accept():
            while not closed.is_set():
                try:
                    client, _ = listener.accept()
                except TimeoutError:
                    continue
                except OSError:
                    break
                threading.Thread(target=forward, args=(client,), daemon=True).start()

        thread = threading.Thread(target=accept, daemon=True)
        thread.start()
        try:
            yield dict(endpoint, address=f"127.0.0.1:{listener.getsockname()[1]}"), down
        finally:
            closed.set()
            thread.join(timeout=2)


def reconnect(binary, root, artifact):
    with (
        server(binary, root, artifact, 1) as (endpoint, worker),
        impaired(endpoint) as (link, down),
    ):
        cfg = configuration(root, artifact, [link])
        cmd = command(binary, root, cfg, "disconnect", [300000])
        with invoke(cmd) as coordinator:
            with freeze(worker, binary):
                # Block the command and subscriber connections at the same
                # authority boundary. The controller's local decision persists.
                wait_for(
                    lambda: frames(cmd[4] / "events.ndjson"),
                    lambda f: any(e["phase"] == "waiting" for e in f),
                )
                down.set()
                decision = json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout)
                assert decision["status"] == "unconfirmed"
                assert (cmd[4] / "cancelled").is_file()
                down.clear()
                restored = json.loads(check([binary, "cancel", cmd[2], cmd[4]]).stdout)
                assert restored["status"] == "stopped"
                assert evaluator(worker, binary) is None
            out, _ = coordinator.communicate(timeout=25)
            assert not out and coordinator.returncode
        assert_refused(binary, "resume", *cmd[2:])
        assert not any(
            e["phase"] == "accepted" for e in frames(cmd[4] / "events.ndjson")
        )
        print(
            "Delayed TLS partition preserved the cancellation decision. Reconnect confirmed termination."
        )


def interrupted_history(binary, root):
    path = root / "history.ebo"
    path.write_text("...std::prelude. pub sample(x) = if(x==0,17,1/x).")
    artifact = program(path, "function", "sample")
    with server(binary, root, artifact, 1) as (peer, _):
        cfg = configuration(root, artifact, [peer])
        value, _ = run(binary, root, cfg, "cut-stream", [0])
        assert value == 17
    events = (root / "cut-stream/events.ndjson").read_bytes().splitlines(keepends=True)

    def observe(data):
        location = root / "cut.ndjson"
        location.write_bytes(data)
        return json.loads(check([binary, "replay", location]).stdout)

    assert observe(b"".join(events[:1] + events[2:]))["incomplete"]
    assert observe(b"".join(events)[:-4])["incomplete"]
    assert observe(b"".join(events[1:]))["incomplete"]
    assert not observe(b"".join(events))["incomplete"]
    item = json.loads(events[0])
    item["elapsed_ns"] += 1
    conflict = root / "conflict.ndjson"
    conflict.write_bytes(b"".join(events) + json.dumps(item).encode() + b"\n")
    assert_refused(binary, "canonical", conflict)
    assert_refused(binary, "replay", conflict)
    print(
        "Dropped prefix, middle, truncated tail and conflicting duplicates detected on offline replay."
    )


def compare(binary, root):
    certs(root)
    source = root / "work.ebo"
    source.write_text(WORK)
    artifact = program(source, "function", "work")
    cancellation(binary, root, artifact)
    network(binary, root, artifact)
    partition(binary, root, artifact)
    reconnect(binary, root, artifact)
    interrupted_history(binary, root)
    restore(binary, root)
    reclaim(binary, root, artifact)
    repeated_restart(binary, root)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        compare(options.binary.resolve(), Path(directory).resolve())
