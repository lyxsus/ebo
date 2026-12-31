"""Run the independent distributed oracle against observed cluster CLI peers.

  python3 -m conformance.compare_distributed_observed target/release/ebo
Use --capture NEW_DIRECTORY to keep the synthetic, redacted event streams.
"""

import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import tempfile
from unittest.mock import patch

from . import compare_distributed as oracle


def compare(binary, capture):
    rows = []
    cli = oracle.cli

    def observed(binary, *args):
        if args[0] not in ("run", "resume"):
            return cli(binary, *args)
        trace = capture / f"{len(rows):02}.ndjson"
        out = cli(binary, *args, "--observe", trace)
        frames = [json.loads(line) for line in trace.read_bytes().splitlines()]
        assert frames and len({bytes(e["identity"]["run"]) for e in frames}) == 1
        assert not (trace.stat().st_mode & 0o077)
        producers = defaultdict(list)
        for event in frames:
            producer = event["producer"]
            key = producer["worker_id"], producer["worker_epoch"]
            producers[key].append(event["sequence"])
        assert all(sorted(seq) == list(range(1, len(seq) + 1)) for seq in producers.values())
        counts = Counter((e["kind"], e["phase"]) for e in frames)
        rows.append(
            {
                "trace": trace.name,
                "operation": args[0],
                "frames": len(frames),
                "workers": len(producers) - 1,
                "completed": counts["shard_worker", "completed"],
                "lost": counts["shard_request", "lost"],
                "accepted": counts["shard_request", "accepted"],
                "replayed": counts["shard_request", "replayed"],
                "commands": out["transport"]["commands"],
                "bytes": trace.stat().st_size,
                "status": out["result"]["status"],
            }
        )
        if len(rows) == 1:
            baseline = cli(binary, *args[:5], Path(tmp) / "reference", *args[6:])
            assert out == baseline
        return out

    # Wrap only the process boundary. Keep the solver and expectations
    # independent of both worker instrumentation and the replay decoder.
    with (
        patch.object(oracle, "cli", observed),
        tempfile.TemporaryDirectory() as tmp,
    ):
        oracle.compare(binary)
        oracle.recover(binary, Path(tmp))
    assert len(rows) == 11
    first, *_, loss, replay = rows
    assert first["workers"] == 2
    assert first["commands"] == first["accepted"] == first["completed"] == 3
    assert loss["lost"] == 1 and loss["commands"] == 4 and loss["accepted"] == 3
    assert replay["commands"] == replay["accepted"] == 0 and replay["replayed"] == 3
    print(json.dumps(rows, sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--capture", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as scratch:
        dest = options.capture or Path(scratch) / "telemetry"
        dest.mkdir(mode=0o700, exist_ok=False)
        compare(options.binary.resolve(), dest.resolve())
