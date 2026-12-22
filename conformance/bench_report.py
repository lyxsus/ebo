"""Build a reproducible latency table from the 48 decoder cases."""

import csv
import json
import sys
from pathlib import Path

from bench_summary import summarize

out = Path(sys.argv[1])
rows = []
results = {}
for model in ("gpt2", "qwen3"):
    ref = summarize(out / f"{model}-torch-cpu-cache.jsonl")["ids"][0]
    for engine in ("ebo", "torch", "mlx"):
        for device in ("cpu", "metal"):
            for case in (
                "full",
                "cache",
                "cache-plain" if engine == "ebo" else "cache-eager",
                "int8-cache" if engine == "ebo" else "cache-int8",
            ):
                key = f"{model}-{engine}-{device}-{case}"
                s = summarize(out / f"{key}.jsonl")
                correct = sum(x == y for trial in s["ids"] for x, y in zip(trial, ref, strict=True))
                s["matched"] = correct
                results[key] = s
                rows.append(
                    [
                        model,
                        engine,
                        device,
                        case,
                        *[
                            round(s[k], 3)
                            for k in (
                                "load_s",
                                "first_ms",
                                "prompt_ms",
                                "decode_ms",
                                "min_ms",
                                "max_ms",
                                "tok_s",
                            )
                        ],
                        correct,
                    ]
                )
assert len(rows) == 48
(out / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
with (out / "timings.csv").open("w") as f:
    writer = csv.writer(f)
    writer.writerow(
        [
            "model",
            "engine",
            "device",
            "case",
            "setup_s",
            "first_prompt_ms",
            "warm_prompt_ms",
            "decode_ms",
            "minimum_ms",
            "maximum_ms",
            "tokens_per_s",
            "matched_of_12",
        ]
    )
    writer.writerows(rows)
print(sum(row[-1] for row in rows), "of", 12 * len(rows), "matched")
for row in rows:
    if row[-1] != 12:
        print(row)
