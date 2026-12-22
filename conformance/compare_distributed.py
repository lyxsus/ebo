"""Independent placement optimizer, out-of-order replay and process recovery."""

import argparse
import json
import subprocess
from collections import Counter
from functools import cache
from itertools import combinations, permutations, product
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import EXAMPLES
from conformance.compare_execution import decision
from conformance.compare_live import BITS, X

FILE = EXAMPLES / "compiler/distributed.ebo"
GRANT = EXAMPLES / "compiler/workers.json"


def cli(binary, *args):
    return json.loads(subprocess.check_output([binary, "app", "cluster", *args], timeout=90))


def compare(binary):
    data = cli(binary, "audit", FILE, "deployment")
    deployment = data["deployment"]
    sites = deployment["sites"]
    assert deployment["optimal"] and deployment["replicas"] == 2
    assert deployment["scenarios"] == [0, 1, 2, 4]
    assert [x["name"] for x in sites] == [X + k for k in ("east", "west", "north")]
    plan = json.loads(
        subprocess.check_output(
            [binary, "proof", "plan", "audit", EXAMPLES / "compiler/execute.ebo", "decide", "ctx"],
            timeout=90,
        )
    )
    assert plan["contract"]["bits"] == data["bits"]
    bits = [tuple(t[1:-1] for t in triple) for triple in data["bits"]]
    demand = Counter(batch for row in plan["rows"] for batch in row["batches"])
    assert {int(k): v for k, v in deployment["demand"].items()} == demand
    places = range(len(sites))
    bits_on = [
        tuple(combinations([i for i in places if sites[i]["allowed"] & (1 << b)], 2))
        for b in range(8)
    ]

    @cache
    def route(layout, batch, down):
        active = [i for i in places if not down & (1 << i)]
        # Enumerate every per-bit owner, independent of the Rust subset optimizer.
        order = [1 << i for i in range(8) if batch & (1 << i)]
        options = [[i for i in active if layout[i] & bit] for bit in order]
        best = None
        for assign in product(*options):
            cost = sum(sites[i]["start"] for i in set(assign)) + sum(
                sites[i]["read"] for i in assign
            )
            if best is None or cost < best:
                best = cost
        assert best is not None
        return best

    scored = []
    for placement in product(*bits_on):
        masks = tuple(sum(1 << i for i, pair in enumerate(placement) if k in pair) for k in places)
        if any(m.bit_count() > s["capacity"] for m, s in zip(masks, sites, strict=True)):
            continue
        costs = [
            (route(masks, batch, d), n)
            for d in deployment["scenarios"]
            for batch, n in demand.items()
        ]
        scored.append((sum(c * n for c, n in costs), max(c for c, _ in costs), masks))
    layout = tuple(deployment["assignments"])
    assert min(scored) == (deployment["totalCost"], deployment["worstBatch"], layout)
    assert len(scored) == deployment["tested"]
    truth = {}
    for m in range(256):
        other = sum(1 << BITS.index(t) for i, t in enumerate(bits) if m & (1 << i))
        truth[m] = decision(other)

    seen = set()
    orders = 0
    for row in data["rows"]:
        world = row["world"]
        down = row["offline"]
        assert (world, down) not in seen
        seen.add((world, down))
        assert row["answer"] == truth[world]
        asks = plan["rows"][world]["batches"]
        price = 0
        alternatives = []
        for parts, batch in zip(row["batches"], asks, strict=True):
            assert all(
                not (part & ~layout[i]) and not (part and down & (1 << i))
                for i, part in enumerate(parts)
            )
            assert sum(parts) == batch and sum(p.bit_count() for p in parts) == batch.bit_count()
            cost = sum(
                s["start"] + p.bit_count() * s["read"]
                for s, p in zip(sites, parts, strict=True)
                if p
            )
            assert cost == route(layout, batch, down)
            price += cost
            alternatives.append(tuple(permutations(p for p in parts if p)))
        assert price == row["cost"]
        total = 0
        for schedule in product(*alternatives):
            known = 0
            for batch in schedule:
                for part in batch:
                    assert not (known & part)
                    known |= part
            assert {truth[m] for m in range(256) if (m & known) == (world & known)} == {
                row["answer"]
            }
            total += 1
        orders += total
        assert total == row["orders"]
    assert len(seen) == 1024 and orders == data["orders"]
    print(
        len(scored),
        "legal placements,",
        len(seen),
        "world and outage cases,",
        orders,
        "orders, modeled cost",
        min(scored)[0],
    )


def recover(binary, dir_path):
    def run(op, d, *args):
        return cli(
            binary, op, FILE, "deployment", "currentView", GRANT, dir_path / d, "--verify", *args
        )

    base = run("run", "base")
    assert base["result"]["answer"] == "accepted" and base["referenceVerified"]
    for n in range(4):
        d = f"cut{n}"
        first = run("run", d, "--pause-after", str(n))
        assert first["result"]["status"] == "paused"
        second = run("resume", d, "--reverse")
        assert second["resumedEvents"] == n and second["result"] == base["result"]
        assert second["transport"]["commands"] == 3 - n
    failed = run("run", "lost", "--drop", X + "east")
    assert failed["result"] == base["result"] and failed["transport"]["failures"]
    replay = run("resume", "lost")
    assert replay["transport"]["commands"] == 0 and replay["checkpoint"] == failed["checkpoint"]
    print("Four restart cuts, terminated peer and completed replay matched the reference.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    compare(binary)
    with TemporaryDirectory() as tmp:
        recover(binary, Path(tmp))
