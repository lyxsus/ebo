"""Matched release cost of fresh local Ebo engines.

Run from a trusted checkout. Supply lifecycle_cost executables built with
identical release flags and feature sets. The older binary can use the
unmodified evaluator with the "on" arm removed from the benchmark harness.
"""

import argparse
from hashlib import sha256
import itertools
import json
import math
import os
from pathlib import Path
import statistics
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    if not __debug__:
        parser.error("output and coverage checks require Python assertions")
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "--reference-observed",
        action="store_true",
        help="also time the reference build's on mode when supported",
    )
    parser.add_argument("--cycles", type=int, default=3)
    args = parser.parse_args()
    if not 1 <= args.cycles <= 12:
        parser.error("use one to twelve full permutation cycles")
    cpu = None
    if hasattr(os, "sched_getaffinity"):
        cpu = max(os.sched_getaffinity(0))
        os.sched_setaffinity(0, {cpu})
    modes = {
        "reference": (args.reference, "off"),
        "off": (args.candidate, "off"),
        "lifecycle": (args.candidate, "on"),
    }
    if args.reference_observed:
        modes["previous_lifecycle"] = (args.reference, "on")
    paths = [("reference", args.reference), ("candidate", args.candidate)]
    hashes = {k: sha256(p.read_bytes()).hexdigest() for k, p in paths}
    trials = []
    orders = list(itertools.permutations(modes)) * args.cycles
    with args.output.open("x") as output:
        for number, order in enumerate(orders):
            for rank, mode in enumerate(order):
                binary, setting = modes[mode]
                lines = subprocess.check_output([binary.resolve(), setting], text=True, timeout=120)
                samples = [tuple(map(int, line.split(","))) for line in lines.splitlines()]
                assert [(n, repeats) for n, repeats, _ in samples] == [(1, 20000), (1024, 25)]
                for size, count, elapsed in samples:
                    assert elapsed > 0
                    trials.append(
                        {
                            "trial": number,
                            "rank": rank,
                            "mode": mode,
                            "size": size,
                            "count": count,
                            "elapsed_ns": elapsed,
                        }
                    )
        summary = {}
        for size in (1, 1024):
            by_mode = {}
            for mode in modes:
                values = [
                    r["elapsed_ns"] / r["count"]
                    for r in trials
                    if r["mode"] == mode and r["size"] == size
                ]
                median = statistics.median(values)
                by_mode[mode] = {
                    "median_ns": round(median, 2),
                    "p95_ns": round(sorted(values)[math.ceil(0.95 * len(values)) - 1], 2),
                    "percent_vs_reference": round(
                        100 * (median / by_mode.get("reference", {}).get("median_ns", median) - 1),
                        2,
                    ),
                }
            summary[size] = by_mode
        result = {
            "cpu": cpu,
            "builds": hashes,
            "samples_per_case": len(orders),
            "summary": summary,
            "trials": trials,
        }
        json.dump(result, output, indent=2)
        output.write("\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
