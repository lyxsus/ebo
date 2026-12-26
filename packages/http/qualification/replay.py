#!/usr/bin/env python3
"""Reproduce the isolated native transport comparison without rebuilding Cargo.

Only existing, mutually compatible release rlibs are accepted. The fixture
uses real Ebo runtime types and the actual before/after transport sources;
it does not execute the Ebo CLI. The strict package qualifier remains needed.
"""

import argparse
import hashlib
import json
import os
import shutil
import signal
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(HERE.parent))
from qualify import loopback

FLOOR = 44 * 1024**3
FOOTPRINT = 450 * 1024**2
TRANSPORT = "crates/ebo-cli/src/net.rs"
BASELINE = "2252ab741d83a6a52cc69d92ddcb52b7143ac894"
EXPECTED = ["first", "second", "first"]
ABBA = ["baseline", "current", "current", "baseline"] * 4


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def compile_harness(arm, source, output, runtime, ureq):
    template = (HERE / "transport.rs.in").read_text()
    expected = '["first", "second", "first"]'
    if arm == "baseline":
        expected += ".repeat(3)"
    harness = output / f"{arm}.rs"
    harness.write_text(
        template.replace("@TRANSPORT@", json.dumps(str(source)))
        .replace("@EXPECTED_HEADERS@", expected)
    )
    binary = output / arm
    argv = [
        "rustc", "--edition=2024", "-C", "opt-level=2",
        "-L", f"dependency={runtime.parent}",
        "--extern", f"ebo_runtime={runtime}",
        "--extern", f"ureq={ureq}",
        "-o", str(binary), str(harness),
    ]
    for directory in sorted(runtime.parent.parent.glob("build/*/out")):
        if any(directory.glob("*.a")):
            argv.extend(["-L", f"native={directory}"])
    process = subprocess.Popen(argv, start_new_session=True)
    try:
        while process.poll() is None:
            time.sleep(0.2)
            footprint = sum(path.stat().st_size for path in output.iterdir() if path.is_file())
            if shutil.disk_usage(output).free < FLOOR or footprint > FOOTPRINT:
                raise RuntimeError("Disk safety floor or isolated footprint exceeded")
        if process.returncode:
            raise RuntimeError(f"rustc failed with status {process.returncode}")
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait()
    return binary


def measure(arm, binary):
    env = dict(os.environ)
    env["NO_PROXY"] = env["no_proxy"] = "127.0.0.1,localhost"
    with loopback() as server:
        process = subprocess.run(
            [str(binary), f"http://127.0.0.1:{server.server_port}"],
            capture_output=True, text=True, env=env, timeout=20, check=True,
        )
        assert len(server.receipts) == 24
        assert server.connections == (24 if arm == "baseline" else 1)
        assert [row["mark"] for row in server.receipts] == [str(i) for i in range(24)]
        return {
            "arm": arm, "connections": server.connections,
            "requests": len(server.receipts),
            "elapsedMs": float(process.stdout.strip().split("=")[1]),
        }


def summarize(rows):
    stats = {}
    for arm in ("baseline", "current"):
        samples = [row for row in rows if row["arm"] == arm]
        times = [row["elapsedMs"] for row in samples]
        stats[arm] = {
            "runs": len(times),
            "physicalConnectionsPerRun": samples[0]["connections"],
            "medianMs": statistics.median(times),
            "minMs": min(times),
            "maxMs": max(times),
        }
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", required=True, type=Path)
    parser.add_argument("--ureq", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--baseline-rev", default=BASELINE)
    args = parser.parse_args()
    runtime, ureq, output = map(Path.resolve, (args.runtime, args.ureq, args.out))
    if (
        not runtime.is_file() or not ureq.is_file()
        or runtime.suffix != ".rlib" or ureq.suffix != ".rlib"
        or runtime.parent != ureq.parent
    ):
        parser.error("Supply two compatible existing release rlibs in the same deps directory")
    if shutil.disk_usage(output.parent).free < FLOOR + FOOTPRINT:
        parser.error("Insufficient free disk for an isolated qualification")
    output.mkdir(mode=0o700, exist_ok=False)
    baseline = output / "baseline_net.rs"
    baseline.write_bytes(subprocess.check_output([
        "git", "-C", str(REPO), "show", f"{args.baseline_rev}:{TRANSPORT}"
    ]))
    current = REPO / TRANSPORT
    executables = {
        arm: compile_harness(arm, source, output, runtime, ureq)
        for arm, source in (("baseline", baseline), ("current", current))
    }
    rows = [measure(arm, executables[arm]) for arm in ABBA]
    result = {
        "comparison": "Standalone native transport harness, same actual Request/Response types and ureq rlib, not Ebo CLI",
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "runtimeRlib": runtime.name,
        "ureqRlib": ureq.name,
        "baselineNetSHA256": sha(baseline),
        "currentNetSHA256": sha(current),
        "controls": {
            "exactStatusBody": True,
            "perRequestHeadersIsolated": True,
            "duplicateHeaderResults": {
                "baseline": EXPECTED * 3,
                "candidate": EXPECTED,
            },
        },
        "stats": summarize(rows),
        "rows": rows,
    }
    (output / "aggregate.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result["stats"], indent=2))


if __name__ == "__main__":
    main()
