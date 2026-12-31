"""Check the user-facing ebo app remote commands with an isolated TLS worker."""

import argparse
import json
from pathlib import Path
import tempfile

from .compare_remote import (
    FUNCTION,
    assignment,
    assert_refused,
    certs,
    check,
    configuration,
    document,
    identity,
    program,
    request,
    server,
    status,
    wait_for,
)


def failed_plan(cli, exe, root):
    """An accepted prefix survives failure, skipped work and checked reuse."""
    source = root / "failure.ebo"
    source.write_text("first = 42. bad = first / 0. result = bad + 2.")
    grant = program(source, "plan", "result")
    args = document(root / "failure.args", [])
    expected = [
        (1, "discovered", 0),
        (2, "discovered", 0),
        (3, "discovered", 0),
        (1, "queued", 0),
        (1, "started", 0),
        (1, "completed", 1),
        (2, "queued", 1),
        (2, "started", 1),
        (2, "failed", 1),
        (3, "skipped", 1),
    ]
    reference = None
    with server(exe, root, grant, 1, launcher=cli) as (peer, _):
        for mode in ("off", "lifecycle", "progress", "diagnostic"):
            client = document(root / "failure.json", configuration(root, grant, [peer], mode))
            job = root / ("failure-" + mode)
            for action, filename, receipt in (
                ("run", "events.ndjson", "accepted"),
                ("resume", "events-01.ndjson", "replayed"),
            ):
                message = assert_refused(cli, "app", "remote", action, client, args, job)
                trace = job / filename
                if reference is None:
                    assert "K002" in message
                    reference = message
                assert message == reference
                if mode == "off":
                    assert not trace.exists()
                    continue
                raw = trace.read_bytes()
                assert b"nonzero denominator" not in raw
                rows = [json.loads(line) for line in raw.splitlines()]
                scheduled = [f for f in rows if f["kind"] == "scheduled"]
                assert len(scheduled) == len(expected)
                for frame, (task, phase, count) in zip(scheduled, expected):
                    assert frame["key"]["task_id"] == task and frame["phase"] == phase
                    assert frame["work"] == {
                        "certainty": "exact",
                        "unit": "scheduled_tasks",
                        "accepted": count,
                        "total": 3,
                    }
                assert [
                    (f["parent"]["task_id"], f["phase"])
                    for f in rows
                    if f["kind"] == "remote" and f["phase"] in ("accepted", "replayed")
                ] == [(1, receipt)]
                assert [f["parent"]["task_id"] for f in rows if "assigned" in f] == (
                    [1, 2] if action == "run" else [2]
                )
                reversed_trace = root / "failure-reversed.ndjson"
                reversed_trace.write_bytes(b"".join(reversed(raw.splitlines(True))) + raw)
                assert (
                    check([cli, "app", "remote", "replay", trace]).stdout
                    == check([cli, "app", "remote", "replay", reversed_trace]).stdout
                )
    print("All modes agreed on failure. Observed runs kept 1 of 3 across restart.")


def compare(cli, root):
    certs(root)
    source = root / "walk.ebo"
    source.write_text(FUNCTION)
    grant = program(source, "function", "walk")
    exe = cli.with_name("ebo-remote" + cli.suffix)
    assert exe.is_file(), "build ebo-remote beside ebo"

    def remote(*args):
        return check([cli, "app", "remote", *args]).stdout

    def json_result(*args):
        return json.loads(remote(*args))

    for op in (
        "serve",
        "run",
        "resume",
        "cancel",
        "retain",
        "result",
        "events",
        "snapshot",
        "replay",
        "canonical",
    ):
        assert b"app remote" in remote(op, "--help")
    with server(exe, root, grant, 1, launcher=cli) as (peer, _):
        args = document(root / "input.json", [12])
        client = document(root / "client.json", configuration(root, grant, [peer]))
        run = root / "job"
        assert json_result("run", client, args, run) == 42
        assert json_result("resume", client, args, run) == 42
        assert json_result("result", client, run, "owner") == 42
        assert json_result("cancel", client, run) == {"status": "completed"}
        assert_refused(cli, "app", "remote", "retain", client, run)
        assert_refused(
            cli, "--fast-math", "app", "remote", "run", client, args, root / "bad"
        )
        assert not (root / "bad").exists()
        hello = request(root, peer, {"op": "hello"})
        ticket = request(root, peer, assignment(hello, [12]))["ticket"]
        wait_for(
            lambda: status(root, peer, ticket),
            lambda reply: reply["state"]["phase"] == "complete",
        )
        observer = document(
            root / "observer.json", {"tls": identity(root, "observer"), "worker": peer}
        )
        proof = document(root / "ticket.json", ticket)
        page = json_result("events", observer, proof, "0")
        assert page["ticket"] == ticket and page["frames"][0]["sequence"] == 1
        snapshot = json_result("snapshot", observer, proof)
        assert snapshot["ticket"] == ticket and snapshot["through"] >= len(
            page["frames"]
        )
        assert not snapshot["incomplete"]
        assert (
            request(root, peer, {"op": "release", "ticket": ticket})["reply"]
            == "released"
        )
    source.unlink()
    trace = run / "events.ndjson"
    frames = [json.loads(row) for row in remote("canonical", trace).splitlines()]
    assigned = [row["assigned"] for row in frames if "assigned" in row]
    assert len(assigned) == 1 and assigned[0]["worker_id"] == 1
    assert any(row["producer"] == assigned[0] for row in frames)
    replayed = json_result("replay", trace)
    assert not replayed["incomplete"]
    assert sum(t["phase"] == "accepted" for t in replayed["tasks"]) == 1
    assert not any(
        json.loads(row)["producer"]["worker_id"] is not None
        for row in remote("canonical", run / "events-01.ndjson").splitlines()
    )
    print(
        "ebo app remote served TLS, checked 42, resumed without dispatch and replayed offline."
    )
    print(
        "All ten help paths, cursor and snapshot access, late cancellation and refused retain passed."
    )
    failed_plan(cli, exe, root)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run conformance checks without -O")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    with tempfile.TemporaryDirectory() as tmp:
        compare(parser.parse_args().cli.resolve(), Path(tmp).resolve())
