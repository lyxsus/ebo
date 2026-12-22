"""Independently check M12 policies, actual branch traces and rational messages."""

import argparse
import json
import subprocess
from collections import Counter
from fractions import Fraction as F
from itertools import product
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import BO, EXAMPLES, FACTS, sparql
from conformance.compare_live import BITS, reference
from conformance.model import Context


def decision(mask):
    ref = reference(mask)
    if ref.blocker:
        return f"excluded by {ref.blocker}"
    if ref.reason == "insufficient_count":
        return f"count ?w {len(ref.groups)}/2"
    return "accepted" if ref.reason == "present" else "missing"


def compare(binary, plan):
    file = EXAMPLES / "compiler/execute.ebo"
    report = json.loads(
        subprocess.check_output([binary, "proof", "plan", "audit", file, plan, "ctx"], timeout=120)
    )
    contract = report["contract"]
    bits = [tuple(t[1:-1] for t in triple) for triple in contract["bits"]]
    assert len(set(bits)) == 8
    if plan == "decide":
        assert set(bits) == set(BITS)
    totals = Counter()
    branches = {}
    leaves = {}
    for mask, row in enumerate(report["rows"]):
        assert row["world"] == mask and row["status"] == "executed"
        selected = {fact for bit, fact in enumerate(bits) if mask & (1 << bit)}
        if plan == "decide":
            expected = decision(sum(1 << BITS.index(t) for t in selected))
        else:
            graph = (set(FACTS) - set(bits)) | selected
            count = sum((r, w) == BO for r, w, _ in sparql(Context(tuple(graph), "subclass")))
            expected = count if plan == "support" else bool(count)
        assert expected == row["answer"] and type(expected) is type(row["answer"])
        assert len(row["batches"]) <= contract["policy"]["rounds"]
        known = 0
        for batch in row["batches"]:
            assert 0 < batch < 256 and not (batch & known)
            # The next question can depend only on already received bits.
            state = known, known & mask
            assert branches.setdefault(state, batch) == batch
            known |= batch
        state = known, known & mask
        assert leaves.setdefault(state, expected) == expected
        assert known.bit_count() == row["reads"]
        totals["reads"] += row["reads"]
        totals["rows"] += 1
    assert not set(leaves) & set(branches)
    assert (
        totals["rows"] == 256
        and totals["reads"] == {"pair": 522, "support": 896, "decide": 1152}[plan]
    )
    return totals


def pools(binary):
    with TemporaryDirectory() as tmp:
        file = Path(tmp) / "pools.ebo"
        src = [
            ":: = <urn:t:>.",
            "consumer(s,v)=dot(map(exp,s),v)/sum(map(exp,s)).",
            "compiled=compilePool(consumer).",
        ]
        expected = []
        for i, (w, x, y, z) in enumerate(product([1, 2, 4], [-3, 0, 2], [-2, 1], [1, 5])):
            for j, cut in enumerate((1, 2)):
                tokens = [f"[a,{w},{x}]", f"[b,2,{y}]", f"[c,{z},0]"]
                chunks = f"[[{','.join(tokens[:cut])}],[{','.join(tokens[cut:])}]]"
                name = f"case{i}_{j}"
                src.append(f"{name}=executeWeights(compiled,{chunks}).")
                expected.append((name, F(w * x + 2 * y, w + 2 + z)))
        file.write_text("\n".join(src))
        output = json.loads(
            subprocess.check_output([binary, "run", "--checked", "--json", file], timeout=90)
        )["values"]
        for name, answer in expected:
            row = output[name]
            assert row["status"] == "executed" and F(row["answer"]) == answer
            x, y = zip(*row["coordinates"], strict=True)
            assert sum(map(F, x)) / sum(map(F, y)) == answer
        return len(expected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    for name in ("pair", "support", "decide"):
        print(name, dict(compare(binary, name)))
    print("Exact weighted executions", pools(binary))
