"""Exhaustively price projected records and replay both E183 physical plans."""

import argparse
import json
import subprocess
import tempfile
from functools import cache
from itertools import combinations, product
from pathlib import Path

from conformance.compare_skill import FIXTURE, expected, read_archive, sha


def partitions(columns):
    """All set partitions, independently of the Rust subproblem recurrence."""
    if not columns:
        yield ()
        return
    first, *tail = columns
    for rest in partitions(tail):
        yield ((first,), *rest)
        for i, group in enumerate(rest):
            yield (*rest[:i], (first, *group), *rest[i + 1 :])


def optimal(shape, widths, records):
    # Try each projection directly. A projection works if no two inputs
    # with that key disagree in the output group.
    @cache
    def cheapest(group):
        stride = sum(widths[i] for i in group)
        costs = []
        for n in range(len(shape) + 1):
            for axes in combinations(range(len(shape)), n):
                rows = {}
                for x, y in records.items():
                    key = tuple(x[i] for i in axes)
                    outputs = tuple(y[i] for i in group)
                    if rows.setdefault(key, outputs) != outputs:
                        break
                else:
                    costs.append((stride * len(rows) + 7) // 8)
        return min(costs)

    prices = [
        (sum(map(cheapest, choice)), len(choice)) for choice in partitions(range(len(widths)))
    ]
    return min(prices), len(prices)


def decode(blocks, shape, widths, inputs):
    out = [None] * len(widths)
    for block in blocks:
        row = 0
        for axis in block["axes"]:
            row = row * shape[axis] + inputs[axis]
        data = int.from_bytes(bytes.fromhex(block["hex"]), "little")
        data >>= row * sum(block["widths"])
        for i, width in zip(block["fields"], block["widths"], strict=True):
            assert widths[i] == width and out[i] is None
            out[i] = data % (1 << width)
            data >>= width
    return out


def compare(cli: Path, verifier: Path, root: Path) -> None:
    def run(*args):
        return json.loads(subprocess.check_output(args, cwd=root))

    path = root / "skill.ebob"
    bank_path = FIXTURE / "bank.json"
    demo = FIXTURE / "demo.json"
    run(cli, "learn", "skill", "pack", FIXTURE / "skill.json", path)
    raw = path.read_bytes()
    pin = sha(raw)
    files = read_archive(raw)
    spec = json.loads(files["skill.json"])
    host = json.loads(bank_path.read_bytes())
    steps = expected(files, host, json.loads(demo.read_bytes()))
    table = json.loads(files["kernel.json"])
    domain = spec["domain"]
    shape = [*domain["states"], domain["events"]]
    bank = {r["id"]: r["indices"] for r in host["rows"]}
    outputs = [*domain["states"], *([len(bank)] * domain["actions"])]
    widths = [(n - 1).bit_length() for n in outputs]
    records = {
        x: row["next"] + row["actions"]
        for x, row in zip(product(*map(range, shape)), table["rows"], strict=True)
    }
    minimum, count = optimal(shape, widths, records)
    assert minimum == (32, 2) and count == 203
    width = spec["bank"]["width"]
    bits = (width - 1).bit_length()
    cases = len(records)
    coords = cases * width
    base = [path, "--expect", pin, "--bank", bank_path]
    for uses, budget, strategy in [
        (1, 544, "sequential"),
        (8, 544, "direct"),
        (8, 32, "sequential"),
    ]:
        target = root / f"plan-{uses}-{budget}.json"
        report = run(
            cli,
            "learn",
            "skill",
            "discover",
            *base,
            "--uses",
            str(uses),
            "--bytes",
            str(budget),
            "--output",
            target,
        )
        receipt = report["selected"]
        proof = json.loads(target.read_bytes())
        assert receipt["plan"] == sha(target.read_bytes())
        assert receipt["package"] == proof["package"] == pin
        assert receipt["recordsChecked"] == cases and receipt["coordinatesChecked"] == coords
        blocks = proof["blocks"]
        assert (sum(len(bytes.fromhex(b["hex"])) for b in blocks), len(blocks)) == minimum
        assert report["controller"]["widths"] == widths
        dispatch = proof["dispatch"]
        assert dispatch["kind"] == receipt["dispatch"] == strategy
        assert receipt["payloadBytes"] <= budget
        routes = int.from_bytes(bytes.fromhex(dispatch.get("routes", "")), "little")
        for x, y in records.items():
            assert decode(blocks, shape, widths, x) == y
            if strategy == "direct":
                tags = list(range(width))
                for action in y[len(shape) - 1 :]:
                    tags = [tags[i] for i in bank[table["identifiers"][action]]]
                for tag in tags:
                    assert routes % (1 << bits) == tag
                    routes >>= bits
        assert routes == 0
        assert run(cli, "learn", "skill", "verify-plan", *base, "--plan", target) == receipt
        offline = run(
            verifier, path, "--expect", pin, "--plan", bank_path, target, "--simulate", demo
        )
        actual = run(cli, "learn", "skill", "run", *base, "--plan", target, "--input", demo)
        assert offline.pop("steps") == steps == actual["steps"]
        assert offline == actual["plan"] == receipt
    print(
        f"{count} partitions, minimum {minimum[0]} data bytes in {minimum[1]} records per lookup, "
        f"{cases} transitions, {coords} route coordinates, {len(steps)} steps, 3 budgets/reuse policies"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("verifier", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        compare(args.cli.resolve(), args.verifier.resolve(), Path(tmp))
