"""Offline check of a single resident Ebo process with Ebobo's investigation engine."""

import asyncio
import contextlib
import json
import shutil
import sys
import tempfile
from pathlib import Path

FIXTURE = Path(__file__).resolve().parents[1] / "integration/live/investigator.ebo"


def expect(actual, **fields):
    for key, expected in fields.items():
        if key not in actual or actual[key] != expected:
            raise AssertionError(f"Expected {key}={expected!r}, got {actual!r}")


async def exercise(proc):
    async def receive(**expected):
        line = await asyncio.wait_for(proc.stdout.readline(), timeout=30)
        if not line:
            raise RuntimeError(f"Investigator exited before {expected!r}")
        reply = json.loads(line)
        expect(reply, **expected)
        return reply

    async def send(request, **expected):
        proc.stdin.write(json.dumps(request).encode() + b"\n")
        await proc.stdin.drain()
        return await receive(**expected)

    await receive(status="ready", revision=0)
    await send(
        {"inspect": True}, status="running", revision=0,
        stages=["decodeMessage", "classifyMessage", "handle"],
    )
    revision = 0
    previous = ""

    def edit(scope, action, value, receipt_id=None):
        # Replace the last message atomically so the graph stays bounded.
        if receipt_id is None:
            receipt_id = f"urn:message:{revision}"
        triples = (
            f'<{receipt_id}> <urn:investigation:scope> "{scope}" ; '
            f'<urn:investigation:action> "{action}" ; <urn:investigation:value> "{value}" .'
        )
        return {"base": revision, "add": triples, "remove": previous}

    async def event(scope, action, value):
        nonlocal revision, previous
        request = edit(scope, action, value)
        reply = await send(request, status="accepted", revision=revision + 1)
        previous = request["add"]
        revision += 1
        if revision == 1:
            # A transport retry cannot open the same case twice. An unrelated edit
            # advances the feed without disturbing the issued experiment.
            await send(request, status="error", revision=revision, resnapshot=True)
            await send(
                {"base": revision, "add": '<urn:side> <urn:noise> "irrelevant" .'},
                status="idle", revision=revision + 1,
            )
            revision += 1
            # Deliberately submit a fabricated, out-of-order receipt. The owner
            # must retain the pending cache probe and the previous graph.
            rejected = await send(
                edit(scope, "source", "out-of-order"), status="error", revision=revision,
            )
            if "receipt does not match the pending probe" not in rejected["error"]:
                raise AssertionError(f"Wrong rejection: {rejected!r}")
        expect(reply["output"], scope=scope)
        return reply["output"]

    # Only this adapter has access to future observations. Each process output
    # determines which probe can run next. A finding is checked after settlement.
    findings = 0
    last = None
    for scope, observations, answer in [
        ("A", {"cache": "miss", "source": "present"}, "cold-cache"),
        ("B", {"cache": "hit"}, "stale-index"),
        ("C", {"cache": "unknown"}, ""),
    ]:
        out = await event(scope, "prediction-failure", "lookup-missed")
        expect(out, findings=findings, lastFinding=last)
        expect(out["decision"], status="experiment", actionId="cache", spent=0, steps=[])
        for action, value in observations.items():
            expect(out["decision"], status="experiment", actionId=action, answer="")
            if action == "source":
                # Correct probe and scope, but an ID already used by the cache.
                # This must reach Ebobo's replay check past the pending-probe guard.
                used = out["decision"]["steps"][0]["observation"]["id"]
                rejected = await send(
                    edit(scope, action, value, used), status="error", revision=revision,
                )
                if "[T001]" not in rejected["error"] or (
                    "receipt does not match the issued experiment" not in rejected["error"]
                ):
                    raise AssertionError(f"Wrong duplicate-ID rejection: {rejected!r}")
                print(f"Ebobo rejected a reused receipt ID at revision {revision}")
            out = await event(scope, action, value)
            if value == "miss":
                expect(out["decision"], spent=1, tier=1, refuted=["index"])
        findings += bool(answer)
        if answer:
            last = {"scope": scope, "answer": answer}
        expect(out, findings=findings, lastFinding=last)
        decision = out["decision"]
        expect(
            decision, status="consensus" if answer else "outside-model",
            answer=answer, actionId="", spent=4 if "source" in observations else 1,
        )
        actual = [(s["action"], s["observation"]["value"]) for s in decision["steps"]]
        ids = [s["observation"]["id"] for s in decision["steps"]]
        if len(set(ids)) != len(ids):
            raise AssertionError(f"Reused receipt ID for {scope}: {ids!r}")
        if actual != list(observations.items()):
            raise AssertionError(f"Unexpected observation history for {scope}: {actual!r}")
        print(f"Case {scope} at revision {revision}: {actual} -> {answer or decision['status']}")

    await send({"cancel": True}, status="cancelled", revision=revision)
    # Keep stdin open to verify that cancellation itself ends the process.
    if await asyncio.wait_for(proc.wait(), timeout=5) or await proc.stdout.read():
        raise AssertionError("Expected clean shutdown without further events")
    print(f"One live investigator, two map stages, {revision} revisions, {findings} findings, "
          "one outside-model refusal, stale replay and out-of-order receipt rejected, "
          "idle edit and cancellation verified.")


async def main(binary, ebobo):
    with tempfile.TemporaryDirectory(prefix="ebo-investigator-") as directory:
        path = Path(directory) / FIXTURE.name
        shutil.copyfile(FIXTURE, path)
        shutil.copyfile(ebobo / "src/ebobo/investigation/engine.ebo", path.with_name("engine.ebo"))
        proc = await asyncio.create_subprocess_exec(
            binary, "live", path, "investigator", cwd=directory,
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
        )
        try:
            await asyncio.wait_for(exercise(proc), timeout=90)
        finally:
            if proc.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    proc.kill()
                # Drain any buffered output as well, even if the reader timed out.
                await proc.communicate()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("Usage: python3 scripts/check_live_investigator.py EBO_BINARY EBOBO_ROOT")
    asyncio.run(main(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:])))
