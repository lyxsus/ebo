"""Measure matched ebo app cluster CLI builds with and without a live stream."""

from hashlib import sha256
import argparse
import itertools
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time
from .compare_distributed import FILE, GRANT


def execute(cli, root, observed):
    args = [
        cli,
        "app",
        "cluster",
        "run",
        FILE,
        "deployment",
        "currentView",
        GRANT,
        root / "state",
        "--verify",
    ]
    trace = root / "events.ndjson"
    if observed:
        args.extend(["--observe", trace])
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        start = time.monotonic_ns()
        with subprocess.Popen(args, stdout=out, stderr=err) as child:
            _, code, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(code)
            wall_ns = time.monotonic_ns() - start
        out.seek(0)
        err.seek(0)
        assert child.returncode == 0 and not err.read()
        response = out.read()
    data = json.loads(response)
    assert data["result"]["answer"] == "accepted" and data["referenceVerified"]
    assert data["transport"]["commands"] == 3 and data["cost"] == 19
    events = [json.loads(row) for row in trace.read_bytes().splitlines()] if observed else []
    if observed:
        assert len(events) == 18 and sum(e["phase"] == "accepted" for e in events) == 3
    else:
        assert not trace.exists()
    return data, {
        "ms": wall_ns / 1e6,
        "cpu_ms": (usage.ru_utime + usage.ru_stime) * 1000,
        "rss_kib": usage.ru_maxrss,
        "events": len(events),
        "bytes": trace.stat().st_size if observed else 0,
        "stdout_sha256": sha256(response).hexdigest(),
    }


def main():
    p = argparse.ArgumentParser(description=__doc__)
    if not __debug__:
        p.error("output and coverage checks require Python assertions")
    p.add_argument("reference", type=Path)
    p.add_argument("candidate", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--cycles", type=int, default=3)
    a = p.parse_args()
    if not 1 <= a.cycles <= 12:
        p.error("use one to twelve full permutation cycles")
    modes = {"reference": a.reference, "off": a.candidate, "observed": a.candidate}
    expected = None
    trials = []
    with a.output.open("x") as f:
        for i, order in enumerate([tuple(modes), *list(itertools.permutations(modes)) * a.cycles]):
            for rank, mode in enumerate(order):
                with tempfile.TemporaryDirectory() as path:
                    answer, row = execute(modes[mode].resolve(), Path(path), mode == "observed")
                if expected is None:
                    expected = answer
                assert answer == expected
                if i:
                    trials.append({"trial": i, "mode": mode, "rank": rank, **row})
        summary = {}
        for mode in modes:
            rows = [r for r in trials if r["mode"] == mode]
            median = statistics.median(r["ms"] for r in rows)
            summary[mode] = {
                "median_ms": median,
                "p95_ms": sorted(r["ms"] for r in rows)[math.ceil(0.95 * len(rows)) - 1],
                "median_cpu_ms": statistics.median(r["cpu_ms"] for r in rows),
                "median_rss_kib": statistics.median(r["rss_kib"] for r in rows),
                "percent_vs_reference": round(
                    100 * (median / summary.get("reference", {}).get("median_ms", median) - 1), 2
                ),
            }
        builds = {k: sha256(p.read_bytes()).hexdigest() for k, p in modes.items() if k != "off"}
        json.dump({"builds": builds, "trials": trials, "summary": summary}, f, indent=2)
        f.write("\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
