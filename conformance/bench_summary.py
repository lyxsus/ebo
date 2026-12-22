"""Reduce decoder benchmark JSONL. All measurements exclude repetition zero."""

import json
import sys
from pathlib import Path
from statistics import median


def summarize(path):
    records = [json.loads(s) for s in path.read_text().splitlines()]
    if len(records) != 4:
        raise ValueError(f"{path}: expected warm-up and three trials")
    prefill = [r["steps"][0] for r in records[1:]]
    decode = [v for r in records[1:] for v in r["steps"][1:]]
    times = [v["ms"] for v in decode]
    out = {
        "load_s": records[0]["load"],
        "first_ms": records[0]["steps"][0]["ms"],
        "prompt_ms": median(v["ms"] for v in prefill),
        "decode_ms": median(times),
        "min_ms": min(times),
        "max_ms": max(times),
        "tok_s": 1000 / median(times),
        "ids": [[s["id"] for s in r["steps"]] for r in records[1:]],
    }
    for key in decode[0].get("profile", {}):
        values = [v["profile"][key] for v in decode]
        out[key] = [
            median(x[0] for x in values),
            median(x[1] for x in values) / 1e6,
            median(x[2] for x in values),
        ]
    return out


if __name__ == "__main__":
    results = {}
    for root in sys.argv[1:]:
        for path in sorted(Path(root).glob("*.jsonl")):
            if len(path.read_text().splitlines()) == 4:
                assert path.stem not in results
                results[path.stem] = summarize(path)
    print(json.dumps(results, indent=2))
