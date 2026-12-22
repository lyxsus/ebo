"""Compare long-lived stdio with the immutable cold session protocol on the same host."""

import argparse
import json
import statistics
import subprocess
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


@contextmanager
def serve(binary, program, channels, device="cpu", capacity=1, cache_mib=None):
    args = [
        binary,
        "app",
        "session",
        "serve",
        "--offline",
        program,
        "answer",
        "--device",
        device,
        "--capacity",
        str(capacity),
    ]
    if cache_mib is not None:
        args.extend(["--model-cache-mib", str(cache_mib)])
    for channel in channels:
        args.extend(["--permit", channel])
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:

        def request(op, session, **fields):
            frame = {"op": op, "session": session, **fields}
            print(json.dumps(frame, allow_nan=False), file=child.stdin, flush=True)
            response = child.stdout.readline()
            if not response:
                raise RuntimeError("Ebo closed the stream")
            result = json.loads(response)
            if not result["ok"] or result["session"] != session:
                raise RuntimeError(str(result.get("error", "wrong session")))
            return result

        try:
            yield request
        finally:
            child.stdin.close()
            if child.wait(timeout=30) != 0:
                raise RuntimeError("Ebo process failed")


def supply(request, state, value):
    pending = state["pending"]
    return request(
        "reply", state["session"], id=pending["id"], channel=pending["channel"], value=value
    )


def cold(binary, program, name, channels, samples, folder):
    def step(op, *args):
        return json.loads(
            subprocess.check_output([binary, "app", "session", op, "--offline", *args], cwd=folder)
        )

    start = time.perf_counter_ns()
    states = [step("start", program, "answer", name, "state0")]
    for i, (channel, value) in enumerate(zip(channels, samples, strict=True)):
        pending = states[-1]["pending"]
        assert pending["channel"] == channel
        (folder / "reply").write_text(json.dumps({"id": pending["id"], "value": value}))
        states.append(
            step("resume", program, f"state{i}", "reply", f"state{i + 1}", "--permit", channel)
        )
    assert states[-1]["pending"] is None
    return states, time.perf_counter_ns() - start


def trajectory(request, name, samples, expected=None):
    start = time.perf_counter_ns()
    state = request("start", name)
    for i, sample in enumerate(samples):
        if expected:
            assert request("checkpoint", name)["checkpoint"] == expected[i]
        state = supply(request, state, sample)
    assert state["state"] == "done"
    checkpoint = request("checkpoint", name)["checkpoint"]
    request("close", name)
    return checkpoint, state["work"], time.perf_counter_ns() - start


def profile(binary, program, channels, samples, trials, device):
    # Pin the same profile in each equality check. The cold path uses CPU.
    name = "trajectory"
    with tempfile.TemporaryDirectory() as tmp:
        states, _ = cold(binary, program, name, channels, samples, Path(tmp))
    with serve(binary, program, set(channels)) as request:
        cp, work, _ = trajectory(request, name, samples, states)
        assert cp == states[-1]
        if program.name == "resident.ebo":
            assert cp["result"][0] == 3
            assert work["chunks"] == 9 and work["packedProducts"] == 13
        else:
            assert cp["result"] == [6, 1, 2]
        for cut, prior in enumerate(states):
            state = request("restore", name, checkpoint=prior)
            assert state["pending"] == prior["pending"]
            for sample in samples[cut:]:
                state = supply(request, state, sample)
            assert request("checkpoint", name)["checkpoint"] == cp
            assert request("inspect", name)["work"] == work
            request("close", name)
    if device == "metal":
        with serve(binary, program, set(channels), device) as request:
            cp, work, _ = trajectory(request, name, samples)
            assert cp["profile"].endswith("metal-checked")
            assert work["packedUploads"] == 1 and work["metalProducts"] > 0
            assert cp["result"][0] == states[-1]["result"][0]
            for actual, ref in zip(cp["result"][1], states[-1]["result"][1], strict=True):
                assert abs(actual - ref) < 1e-5
            assert request("restore", name, checkpoint=cp)["result"] == cp["result"]
        print(program.name, "Metal replay passed", work)
        return
    # Both paths produce the same final checkpoint. The file path also writes
    # intermediate checkpoints. No process startup or fsync in the warm loop.
    warm = []
    cold_times = []
    started = time.perf_counter_ns()
    with serve(binary, program, set(channels)) as request:
        assert trajectory(request, name, samples)[0] == cp
        startup = time.perf_counter_ns() - started
        for trial in range(trials):
            case = f"trial-{trial}"
            with tempfile.TemporaryDirectory() as tmp:
                want, cold_time = cold(binary, program, case, channels, samples, Path(tmp))
            actual, work, elapsed = trajectory(request, case, samples)
            assert actual == want[-1]
            warm.append(elapsed)
            cold_times.append(cold_time)
    print(
        program.name,
        "CPU matching checkpoints",
        len(states),
        "restore cuts",
        len(states),
        "trials",
        trials,
        "first live trajectory ms",
        round(startup / 1e6, 3),
        "median cold ms",
        round(statistics.median(cold_times) / 1e6, 3),
        "median warm ms",
        round(statistics.median(warm) / 1e6, 3),
        "last work",
        work,
        flush=True,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--apprentice", type=Path, help="optional path to core_transfer")
    parser.add_argument("--device", choices=["cpu", "metal"], default="cpu")
    args = parser.parse_args()
    if args.trials < 1:
        parser.error("trials must be positive")
    binary = args.binary.resolve()
    profile(
        binary,
        ROOT / "examples/training/resident.ebo",
        ["labels"] * 3,
        [[0.0] * 5, [1.0, 0, 1, 0, 1], [0.0] * 5],
        args.trials,
        args.device,
    )
    if args.apprentice:
        # The unmodified three-request policy on prescribed offline scores.
        path = args.apprentice
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "investigation.ebo"
            source.write_text(
                "seed=0. episode=0. temperature=1. explore=false. score(x)=toList(x).\n"
                + (path / "ranking.ebo").read_text()
                + (path / "read.ebo").read_text()
            )
            scores = [[1.0, 5, 5, 3, 1, 0, 7, 2]] * 3
            profile(binary, source, ["first", "second", "third"], scores, args.trials, "cpu")


if __name__ == "__main__":
    main()
