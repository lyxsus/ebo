"""Rotating, single-host CLI trials. This is not a multi-host latency test.

All programs, inputs and credentials are synthetic. A fresh worker is spun up
for each workload. Only timings, counts, sizes and build hashes are retained.
"""

import argparse
import contextlib
from concurrent.futures import ThreadPoolExecutor
import socket
import struct
import ssl
import hashlib
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile
import threading
import time

from .compare_remote import (
    PROTOCOL,
    assignment,
    certs,
    configuration,
    document,
    program,
    request,
    server,
    status,
    wait_for,
)

MODES = ("off", "lifecycle", "progress", "diagnostic")
CPU = """...std::prelude.
...std::collections.
...std::text.
pub work(n) = {
    step(a,i) = if(matchesRegex("sample-23","^[a-z]+-[0-9]+$"),a + 1,a).
    iterate(0,n,step)
}.
"""
# Keep the job active long enough to exercise the reader after its snapshot fills.
PROBE_ITEMS = 500_000
CASES = {
    "single": ("...std::prelude. pub work(n) = n+1.", [41], 42),
    "map": (
        "...std::prelude. pub work(xs) = map(x=>x*2,xs).",
        [list(range(512))],
        [n * 2 for n in range(512)],
    ),
    "cpu": (CPU, [35000], 35000),
}


def summary(values):
    return {
        "median": statistics.median(values),
        "p95": sorted(values)[math.ceil(0.95 * len(values)) - 1],
    }


def run(command, expected):
    start = time.monotonic_ns()
    child = subprocess.run(command, capture_output=True, timeout=90, check=False)
    elapsed = (time.monotonic_ns() - start) / 1e6
    if child.returncode:
        raise RuntimeError(f"{command[1]} failed with status {child.returncode}")
    if json.loads(child.stdout) != expected:
        raise RuntimeError(f"{command[1]} disagrees with the reference")
    return {"ms": elapsed, "warnings": bool(child.stderr)}


def map_coverage(frames, size, gap):
    # Count terminal work at exactly one depth. A successful native batch
    # can cover the whole suffix without any nested compact call events.
    completed = [e for e in frames if e["phase"] == "completed"]
    maps = [e for e in completed if e["kind"] == "native_map"]
    if not maps:
        assert gap, "missing map terminal without an explicit gap"
        return {"compact_items": None, "compiled_items": None}
    assert len(maps) == 1
    assert maps[0]["work"] == {
        "certainty": "exact",
        "unit": "map_items",
        "accepted": size,
        "total": size,
    }
    children = [e for e in completed if e["parent"] == maps[0]["key"]]
    compact = sum(e["kind"] == "call" for e in children)
    kernels = [
        e["work"] for e in children if e["kind"] == "native" and e.get("backend") == "cranelift"
    ]
    assert all(w["unit"] == "map_items" and w["accepted"] == w["total"] for w in kernels)
    compiled = sum(w["accepted"] for w in kernels)
    assert compact + compiled <= size
    assert gap or compact + compiled == size, "unexplained missing map work"
    return {"compact_items": compact, "compiled_items": compiled}


def measured(root, binary, reference, name, repeats, previous=None):
    code, args, expected = CASES[name]
    source = root / (name + ".ebo")
    source.write_text(code)
    artifact = program(source, "function", "work")
    data = document(root / (name + ".args"), args)
    trials = []
    with contextlib.ExitStack() as stack:
        clients = {}
        builds = [("", binary)]
        if previous is not None:
            builds.append(("prior_", previous))
        for number, (prefix, tool) in enumerate(builds, 1):
            # Pair each coordinator with its own matching supervisor. No
            # protocol or program is sent from one build to another.
            endpoint, _ = stack.enter_context(server(tool, root, artifact, number))
            for setting in MODES:
                label = prefix + setting
                client = document(
                    root / (name + label + ".json"),
                    configuration(root, artifact, [endpoint], setting),
                )
                clients[label] = (tool, client, setting)
        order = [*clients, "direct"]
        for trial in range(-1, repeats):
            i = trial % len(order)
            for rank, mode in enumerate(order[i:] + order[:i]):
                if mode == "direct":
                    result = run([reference, "apply", source, "work", json.dumps(args)], expected)
                else:
                    # Keep disk use proportional to one run. Cleanup is outside
                    # the timed command and never removes caller-supplied data.
                    with tempfile.TemporaryDirectory(dir=root) as scratch:
                        dest = Path(scratch) / "run"
                        tool, client, setting = clients[mode]
                        try:
                            result = run([tool, "run", client, data, dest], expected)
                        except (RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
                            raise RuntimeError(f"{name}, {mode}, trial {trial}: {error}") from error
                        events = dest / "events.ndjson"
                        if setting == "off":
                            assert not events.exists()
                        else:
                            frames = [json.loads(line) for line in events.read_bytes().splitlines()]
                            assert sum(e["phase"] == "accepted" for e in frames) == 1
                            assert (
                                sum(
                                    e["kind"] == "evaluation"
                                    and e["phase"] == "completed"
                                    and e["producer"]["worker_id"] is None
                                    for e in frames
                                )
                                == 1
                            )
                            result.update(
                                events=len(frames),
                                bytes=events.stat().st_size,
                                omissions=max(e["omitted_tasks"] for e in frames),
                                coverage_gap=any(e["kind"] == "coverage" for e in frames),
                                worker_frames=sum(
                                    e["producer"]["worker_id"] is not None for e in frames
                                ),
                            )
                            if name == "map":
                                result.update(
                                    map_coverage(frames, len(expected), result["coverage_gap"])
                                )
                if trial >= 0:
                    trials.append({"trial": trial, "rank": rank, "mode": mode, **result})
    groups = {mode: summary([r["ms"] for r in trials if r["mode"] == mode]) for mode in order}
    relative = {
        mode: round(100 * (groups[mode]["median"] / groups["off"]["median"] - 1), 2)
        for mode in MODES[1:]
    }
    data = {"timing_ms": groups, "percent_vs_remote_off": relative, "trials": trials}
    if previous is not None:
        data["percent_vs_prior_same_mode"] = {
            mode: round(100 * (groups[mode]["median"] / groups["prior_" + mode]["median"] - 1), 2)
            for mode in MODES
        }
    return data


def visibility(root, binary, repeats):
    """Use the sending machine's monotonic clock for both endpoints.

    From the beginning of submit to receipt of the first page includes TLS,
    admission, launch and execution up to the first observable event.
    """
    source = root / "latency.ebo"
    source.write_text(CPU)
    artifact = program(source, "function", "work")
    trials = []
    with server(binary, root, artifact, 1) as (endpoint, _):
        hello = request(root, endpoint, {"op": "hello"})
        for i in range(-1, repeats):
            job = assignment(hello, [PROBE_ITEMS])
            job["job"]["mode"] = "lifecycle"
            begin = time.monotonic_ns()
            ticket = request(root, endpoint, job)["ticket"]
            event = {"op": "events", "ticket": ticket, "after": 0}
            first = wait_for(
                lambda: request(root, endpoint, event, role="observer"), lambda r: r.get("frames")
            )
            observed = time.monotonic_ns()
            assert any(e["phase"] == "started" for e in first["frames"])
            live = status(root, endpoint, ticket)["state"]["phase"] == "running"
            done = wait_for(
                lambda: status(root, endpoint, ticket), lambda r: r["state"]["phase"] != "running"
            )
            assert done["state"] == {"phase": "complete", "value": PROBE_ITEMS}
            assert (
                request(root, endpoint, {"op": "release", "ticket": ticket})["reply"] == "released"
            )
            if i >= 0:
                trials.append(
                    {"ms": (observed - begin) / 1e6, "live": live, "incomplete": done["incomplete"]}
                )
    return {"submit_to_first_page_ms": summary([r["ms"] for r in trials]), "trials": trials}


def drain_pages(root, endpoint, ticket, stopped):
    """Read at the maximum page size independently of result polling."""
    cursor = 0
    while True:
        # A request that starts after completion sees the final prefix.
        final = stopped.is_set()
        page = request(
            root,
            endpoint,
            {"op": "events", "ticket": ticket, "after": cursor, "limit": 256},
            role="observer",
        )
        assert page["ticket"] == ticket
        assert len(page["frames"]) <= 256
        for frame in page["frames"]:
            assert frame["sequence"] == cursor + 1
            cursor += 1
        assert cursor <= page["last"]
        if cursor == page["last"]:
            if final:
                return cursor
            stopped.wait(0.001)
        else:
            assert page["frames"]


def subscribers(root, binary, repeats):
    """Time one worker with a draining, stalled, or disconnected observer.

    A stalled reader asks for a large snapshot and leaves its TLS socket
    unread until completion. The controller polls over a different channel.
    """
    source = root / "subscriber.ebo"
    source.write_text(CPU)
    artifact = program(source, "function", "work")
    samples = []
    modes = ("none", "drain", "stalled", "disconnect")
    with server(binary, root, artifact, 1) as (endpoint, _):
        hello = request(root, endpoint, {"op": "hello"})
        for i in range(-1, repeats):
            j = i % len(modes)
            for mode in modes[j:] + modes[:j]:
                job = assignment(hello, [PROBE_ITEMS])
                begin = time.monotonic_ns()
                ticket = request(root, endpoint, job)["ticket"]
                cursor = 0
                launched = None
                with contextlib.ExitStack() as stack:
                    if mode == "drain":
                        stopped = threading.Event()
                        pool = stack.enter_context(ThreadPoolExecutor(max_workers=1))
                        stack.callback(stopped.set)
                        drained = pool.submit(drain_pages, root, endpoint, ticket, stopped)
                    while True:
                        poll = status(root, endpoint, ticket)
                        if poll["state"]["phase"] != "running":
                            break
                        if time.monotonic_ns() - begin > 30_000_000_000:
                            raise TimeoutError("worker did not finish")
                        if (
                            mode in ("stalled", "disconnect")
                            and launched is None
                            and poll["last"] >= 1024
                        ):
                            tls = ssl.create_default_context(cafile=str(root / "ca.pem"))
                            tls.minimum_version = ssl.TLSVersion.TLSv1_3
                            tls.set_alpn_protocols(["ebo-remote/1"])
                            tls.load_cert_chain(root / "observer.pem", root / "observer.key")
                            host, port = endpoint["address"].rsplit(":", 1)
                            assert host == "127.0.0.1"
                            conn = stack.enter_context(
                                socket.create_connection((host, int(port)), timeout=5)
                            )
                            conn.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
                            peer = stack.enter_context(
                                tls.wrap_socket(conn, server_hostname="localhost")
                            )
                            assert peer.selected_alpn_protocol() == "ebo-remote/1"
                            message = json.dumps(
                                {
                                    "version": PROTOCOL,
                                    "message": {"op": "snapshot", "ticket": ticket},
                                }
                            ).encode()
                            peer.sendall(struct.pack("!I", len(message)) + message)
                            if mode == "disconnect":
                                peer.close()
                            launched = time.monotonic_ns()
                            if status(root, endpoint, ticket)["state"]["phase"] != "running":
                                raise RuntimeError(
                                    f"{mode}, trial {i}: worker finished before probe"
                                )
                        time.sleep(0.005)
                    ended = time.monotonic_ns()
                    if mode in ("stalled", "disconnect"):
                        if launched is None or launched >= ended:
                            raise RuntimeError(f"{mode}, trial {i}: missed reader window")
                    if mode == "drain":
                        stopped.set()
                        # Finalize the observer after the measured terminal
                        # poll. This cannot delay the recorded result.
                        cursor = drained.result(timeout=30)
                        assert cursor == poll["last"] > 0
                    assert poll["state"] == {"phase": "complete", "value": PROBE_ITEMS}
                    assert (
                        request(root, endpoint, {"op": "release", "ticket": ticket})["reply"]
                        == "released"
                    )
                if i >= 0:
                    samples.append(
                        {
                            "mode": mode,
                            "trial": i,
                            "ms": (ended - begin) / 1e6,
                            "cursor": cursor,
                            "retained": poll["last"],
                            "incomplete": poll["incomplete"],
                            "after_request_ms": (ended - launched) / 1e6 if launched else None,
                        }
                    )
    return {
        "submit_to_terminal_ms": {
            mode: summary([r["ms"] for r in samples if r["mode"] == mode]) for mode in modes
        },
        "trials": samples,
    }


def recovery(root, binary, repeats):
    """Restart after a real receipt. Time recovery separately from offline replay."""
    from .compare_remote_recovery import frames, invoke

    total = 10
    source = root / "restart.ebo"
    source.write_text("s0 = 1. " + " ".join(f"s{n} = s{n - 1} + 1." for n in range(1, total)))
    artifact = program(source, "plan", f"s{total - 1}")
    trials = []
    with server(binary, root, artifact, 1) as (endpoint, _):
        client = document(
            root / "recovery.json", configuration(root, artifact, [endpoint], retries=2)
        )
        args = document(root / "empty.json", [])
        for i in range(-1, repeats):
            folder = root / f"recovery-{i}"
            with invoke([binary, "run", client, args, folder]) as process:
                wait_for(
                    lambda: frames(folder / "events.ndjson"),
                    lambda batch: any(f["phase"] == "accepted" for f in batch),
                )
                assert process.poll() is None
                process.kill()
                process.communicate(timeout=10)
            resumed = run([binary, "resume", client, args, folder], total)
            trace = folder / "events-01.ndjson"
            events = frames(trace)
            receipts = [
                f
                for f in events
                if f["kind"] == "remote" and f["phase"] in ("accepted", "replayed")
            ]
            assert len(receipts) == total == len({f["key"]["task_id"] for f in receipts})
            prior = sum(f["phase"] == "replayed" for f in receipts)
            assert 0 < prior < total
            repeat = run([binary, "resume", client, args, folder], total)
            again = frames(folder / "events-02.ndjson")
            assert not any(
                f["producer"]["worker_id"] is not None or f["phase"] == "accepted" for f in again
            )
            assert sum(f["phase"] == "replayed" for f in again) == total
            start = time.monotonic_ns()
            result = subprocess.check_output([binary, "replay", trace], timeout=30)
            replay_ms = (time.monotonic_ns() - start) / 1e6
            assert json.loads(result)["tasks"]
            if i >= 0:
                trials.append(
                    {
                        "trial": i,
                        "previously_verified": prior,
                        "new_receipts": total - prior,
                        "resume_ms": resumed["ms"],
                        "completed_resume_ms": repeat["ms"],
                        "offline_replay_ms": replay_ms,
                        "incomplete": json.loads(result)["incomplete"],
                    }
                )
    return {
        k: summary([r[k] for r in trials])
        for k in ("resume_ms", "completed_resume_ms", "offline_replay_ms")
    } | {"trials": trials}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    if not __debug__:
        parser.error("output and coverage checks require Python assertions")
    parser.add_argument("binary", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--trials", default=10, type=int)
    parser.add_argument("--previous-remote", type=Path, help="interleave a prior ebo-remote build")
    options = parser.parse_args()
    if not 3 <= options.trials <= 50:
        parser.error("use 3 to 50 trials")
    binary = options.binary.resolve()
    reference = options.reference.resolve()
    previous = options.previous_remote.resolve(strict=True) if options.previous_remote else None
    with options.output.open("x") as log, tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        certs(root)
        data = {
            "runtime": hashlib.sha256(binary.read_bytes()).hexdigest(),
            "direct": hashlib.sha256(reference.read_bytes()).hexdigest(),
            "trials": options.trials,
            "probe_iterations": PROBE_ITEMS,
            "transport": "one host, TLS loopback",
        }
        if previous is not None:
            data["previous_remote"] = hashlib.sha256(previous.read_bytes()).hexdigest()

        def save(*, complete=False):
            # Keep completed sections if a later probe fails. A partial
            # series must never be mistaken for a qualified result.
            data["complete"] = complete
            log.seek(0)
            json.dump(data, log, indent=2)
            log.write("\n")
            log.truncate()
            log.flush()

        for name in CASES:
            result = measured(root, binary, reference, name, options.trials, previous)
            data[name] = result
            save()
            print(name, result["percent_vs_remote_off"], flush=True)
            if previous is not None:
                print("vs prior", result["percent_vs_prior_same_mode"], flush=True)
        data["visibility"] = visibility(root, binary, options.trials)
        save()
        print(data["visibility"]["submit_to_first_page_ms"])
        samples = min(options.trials, 10)
        data["subscribers"] = subscribers(root, binary, samples)
        save()
        print("subscribers", data["subscribers"]["submit_to_terminal_ms"], flush=True)
        data["recovery"] = recovery(root, binary, samples)
        print("recovery", data["recovery"]["resume_ms"], flush=True)
        save(complete=True)


if __name__ == "__main__":
    main()
