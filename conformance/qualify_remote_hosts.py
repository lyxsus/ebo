"""Qualify two explicitly configured Ebo worker endpoints with a fixed program.

Use --loopback to exercise the complete procedure with local processes. Neither
this check nor distinct certificates prove physical host separation. Retain
independent infrastructure evidence before qualifying a multi-host setup.
"""

import argparse
import contextlib
import hashlib
import json
from pathlib import Path
import ssl
import subprocess
import tempfile
import time

from .compare_remote import (
    DIAMOND,
    certs,
    configuration,
    document,
    identity,
    program,
    server,
)
from .compare_remote_recovery import frames, invoke


def require(value, message):
    if not value:
        raise RuntimeError(message)


def fingerprint(certificate):
    der = ssl.PEM_cert_to_DER_cert(Path(certificate).read_text("ascii"))
    return hashlib.sha256(der).digest()


def scheduled_progress(events):
    """Check every transition of this four-task plan against completed jobs."""
    dependencies = {1: set(), 2: {1}, 3: {1}, 4: {2, 3}}
    phases = {task: [] for task in dependencies}
    completed = set()
    receipts = set()
    path = []
    for frame in events:
        if frame["producer"]["worker_id"] is not None:
            continue
        if frame["kind"] == "remote" and frame["phase"] in ("accepted", "replayed"):
            receipt = frame["parent"]["task_id"]
            require(receipt not in receipts, "duplicate receipt for one scheduled task")
            receipts.add(receipt)
        if frame["kind"] != "scheduled":
            continue
        task = frame["key"]["task_id"]
        require(task in dependencies, "unexpected scheduled task")
        phases[task].append(frame["phase"])
        edges = {key["task_id"] for key in frame.get("dependencies", [])}
        require(edges == dependencies[task], "unexpected scheduled dependencies")
        if frame["phase"] != "discovered":
            require(edges <= completed, "scheduled before dependency acceptance")
        if frame["phase"] == "completed":
            require(task in receipts, "completion before a checked receipt")
            require(task not in completed, "duplicate scheduled completion")
            completed.add(task)
        expected = {
            "certainty": "exact",
            "unit": "scheduled_tasks",
            "accepted": len(completed),
            "total": 4,
        }
        require(frame["work"] == expected, "stale scheduled progress at " + frame["phase"])
        path.append(len(completed))
    for history in phases.values():
        require(
            history == ["discovered", "queued", "started", "completed"],
            "missing or reordered scheduled transitions",
        )
    require(completed == receipts == set(dependencies), "missing scheduled receipts")
    return path


def qualify(cli, grant, observer, root):
    artifact = grant["program"]
    require(
        artifact["entry"] == "plan"
        and artifact["target"] == "result"
        and Path(artifact["source"]).read_bytes() == DIAMOND.encode()
        and artifact["sha256"] == hashlib.sha256(DIAMOND.encode()).hexdigest(),
        "use only the exact synthetic diamond fixture",
    )
    require(grant.get("mode") in {"lifecycle", "progress", "diagnostic"}, "enable observation")
    workers = grant["workers"]
    require(
        len(workers) == 2
        and len({w["address"] for w in workers}) == 2
        and len({fingerprint(w["certificate"]) for w in workers}) == 2,
        "provide two separate pinned worker endpoints",
    )
    require(
        fingerprint(observer["certificate"]) != fingerprint(grant["tls"]["certificate"]),
        "provide separate read and control identities",
    )
    remote = cli.with_name("ebo-remote" + cli.suffix)
    expected_runtime = hashlib.sha256(remote.read_bytes()).hexdigest()
    args = document(root / "empty.json", [])
    client = document(root / "client.json", grant)
    base = [cli, "app", "remote"]

    def checked(*argv):
        result = subprocess.run([*base, *argv], capture_output=True, timeout=120)
        require(result.returncode == 0, f"{argv[0]} failed")
        return json.loads(result.stdout)

    run = root / "run"
    start = time.monotonic_ns()
    seen = {}
    with invoke([*base, "run", client, args, run]) as process:
        while process.poll() is None:
            batch = frames(run / "events.ndjson")
            # Test a live observation before the enclosing plan has a terminal
            # outcome. Do not infer that a particular worker is still running.
            if not any(
                f["parent"] is None and f["phase"] in ("failed", "completed", "cancelled")
                for f in batch
            ):
                for f in batch:
                    worker = f["producer"]["worker_id"]
                    if worker is not None and f["phase"] == "started" and process.poll() is None:
                        seen.setdefault(worker, (time.monotonic_ns() - start) / 1e6)
            require(time.monotonic_ns() - start < 120_000_000_000, "coordinator timeout")
            time.sleep(0.001)
        out, _ = process.communicate(timeout=15)
        require(
            process.returncode == 0 and json.loads(out) == 42 + 2 + 42 * 42,
            "checked result disagrees with independent arithmetic",
        )
    elapsed = (time.monotonic_ns() - start) / 1e6
    path = run / "events.ndjson"
    events = frames(path)
    progress = scheduled_progress(events)
    accepted = [f for f in events if f["phase"] == "accepted"]
    require(len(accepted) == 4 == len({f["key"]["task_id"] for f in accepted}), "receipt mismatch")
    require(len(seen) == 2, "both workers must be observed before plan completion")
    routes = {
        (f["key"]["task_id"], f["key"]["attempt_id"]): f["assigned"]
        for f in events
        if "assigned" in f
    }
    remote_events = [f for f in events if f["producer"]["worker_id"] is not None]
    require(
        all(
            f["producer"] == routes.get((f["key"]["task_id"], f["key"]["attempt_id"]))
            for f in remote_events
        ),
        "unassigned remote event",
    )
    require(
        all(bytes(f["identity"]["runtime"]).hex() == expected_runtime for f in events),
        "runtime pin mismatch",
    )
    widths = [
        (f["alignment"]["upper_ns"] - f["alignment"]["lower_ns"]) / 1e6 for f in remote_events
    ]
    require(min(widths) >= 0, "invalid clock interval")
    require(not checked("replay", path)["incomplete"], "incomplete history")
    require(checked("resume", client, args, run) == 1808, "completed resume mismatch")
    resumed = frames(run / "events-01.ndjson")
    resumed_progress = scheduled_progress(resumed)
    require(
        not any(f["producer"]["worker_id"] is not None for f in resumed)
        and sum(f["phase"] == "replayed" for f in resumed) == 4,
        "completed resume redispatched work",
    )
    for index, worker in enumerate(workers):
        restricted = grant | {"tls": observer, "workers": [worker]}
        restricted_path = document(root / f"read-only-{index}.json", restricted)
        denied = root / f"denied-{index}"
        probe = subprocess.run(
            [*base, "run", restricted_path, args, denied], capture_output=True, timeout=30
        )
        require(
            probe.returncode
            and b"worker refused negotiation" in probe.stderr
            and not (denied / "events.ndjson").exists(),
            "expected an authenticated observer refusal on each endpoint",
        )
    return {
        "fixture_sha256": artifact["sha256"],
        "runtime_sha256": expected_runtime,
        "result": 1808,
        "receipts": len(accepted),
        "events": len(events),
        "scheduled_accepted": progress,
        "resumed_accepted": resumed_progress,
        "observed_workers": len(seen),
        "start_to_first_worker_events_ms": sorted(seen.values()),
        "start_to_exit_ms": elapsed,
        "widest_alignment_ms": max(widths),
        "replayed_without_dispatch": 4,
        "observer_refusals": 2,
        "physical_separation": "requires independent host evidence",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("output", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--loopback", action="store_true")
    mode.add_argument("--client", type=Path)
    parser.add_argument("--observer-tls", type=Path, help="JSON with ca, certificate and key paths")
    a = parser.parse_args()
    if bool(a.client) != bool(a.observer_tls):
        parser.error("use --client and --observer-tls together")
    cli = a.cli.resolve(strict=True)
    with (
        a.output.open("x") as output,
        tempfile.TemporaryDirectory() as tmp,
        contextlib.ExitStack() as stack,
    ):
        root = Path(tmp).resolve()
        if a.loopback:
            source = root / "diamond.ebo"
            source.write_text(DIAMOND)
            artifact = program(source, "plan", "result")
            certs(root)
            peers = [
                stack.enter_context(
                    server(
                        cli.with_name("ebo-remote" + cli.suffix), root, artifact, i, launcher=cli
                    )
                )[0]
                for i in (1, 2)
            ]
            cfg = configuration(root, artifact, peers)
            observer = identity(root, "observer")
        else:
            cfg = json.loads(a.client.read_bytes())
            observer = json.loads(a.observer_tls.read_bytes())
        result = qualify(cli, cfg, observer, root)
        result["configuration"] = "loopback" if a.loopback else "operator-provisioned"
        json.dump(result, output, indent=2)
        output.write("\n")
        print(json.dumps(result))


if __name__ == "__main__":
    main()
