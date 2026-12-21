"""Independent finite set encoders and exact continuation signatures for M13."""

import argparse
import json
import shutil
import subprocess
from itertools import product
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.check_review import EXAMPLES
from conformance.compare_execution import decision
from conformance.compare_live import BITS, START, X, patch


def reachable_classes(outputs, n, modes):
    # Composition of assignments to the same bit keeps only the last one.
    # List every legal partial assignment instead of refining a partition.
    signatures = [bytearray() for _ in outputs]
    codes = {v: i for i, v in enumerate(sorted(set(outputs)))}
    table = bytes(codes[v] for v in outputs)
    for instructions in product(modes, repeat=n):
        keep = sum(1 << i for i, v in enumerate(instructions) if v is None)
        add = sum(1 << i for i, v in enumerate(instructions) if v)
        for m, sig in enumerate(signatures):
            sig.append(table[(m & keep) | add])
    return len(set(map(bytes, signatures)))


def unpack(data, width, count):
    word = int.from_bytes(bytes(data), "little")
    mask = (1 << width) - 1
    assert word >> (width * count) == 0
    return [(word >> (width * i)) & mask for i in range(count)]


def run(binary, file):
    return json.loads(
        subprocess.check_output([binary, "run", "--checked", "--json", file], timeout=120)
    )["values"]


def sets(binary, folder):
    names = ["a", "b", "c", "d"]
    src = [f":: = <{X}>.", "keys=[a,b,c,d].", "limit(xs)=count(xs)<=1."]
    records = [
        "[" + ",".join(k for b, k in enumerate(names) if m & (1 << b)) + "]" for m in range(16)
    ]
    src.append("rows=[" + ",".join(records) + "].")
    modes = {"snapshot": [None], "insert": [None, True], "mutable": [None, True, False]}
    strategies = ["bitmap", "index", "quotient", "residual", "predictor"]
    for mode in modes:
        for strategy in strategies:
            k = f"{mode}_{strategy}"
            src.append(f'{k}=represent(discover(limit,keys,edits:"{mode}"),strategy:"{strategy}").')
            src.append(f"batch_{k}=packIndex({k},rows).")
    file = folder / "sets.rdfx"
    file.write_text("\n".join(src))
    result = run(binary, file)
    truth = [m.bit_count() <= 1 for m in range(16)]
    sizes = []
    for mode, ops in modes.items():
        states = reachable_classes(truth, 4, ops)
        sizes.append(states)
        for strategy in strategies:
            k = f"{mode}_{strategy}"
            contract = result[k]
            batch = result["batch_" + k]
            assert contract["states"] == states and batch["observations"] == truth
            data = batch["payload"]
            if strategy == "quotient":
                codes = unpack(data, contract["width"], 16)
                assert len(set(codes)) == states
                assert all(
                    truth[x] == truth[y]
                    for x, y in product(range(16), repeat=2)
                    if codes[x] == codes[y]
                )
            elif strategy == "index":
                word = int.from_bytes(bytes(data), "little")
                for m in range(16):
                    count = word & 7
                    word >>= 3
                    assert count == m.bit_count()
                    for i in range(4):
                        if m & (1 << i):
                            assert word & 3 == i
                            word >>= 2
                assert word == 0
            else:
                assert unpack(data, 4, 16) == list(range(16))
    assert sizes == [2, 6, 16]
    print("15 packed layouts, 240 records, count states", sizes)


def query(binary, folder):
    # Generate all inputs as real RDFx snapshots, independently of the Rust
    # domain ordering. The reported bit order differs from the M11 oracle.
    shutil.copytree(EXAMPLES / "queries", folder / "queries")
    shutil.copyfile(EXAMPLES / "review.ttl", folder / "review.ttl")
    (folder / "compiler").mkdir()
    shutil.copyfile(EXAMPLES / "compiler/execute.rdfx", folder / "compiler/execute.rdfx")
    src = [f":: = <{X}>.", 'lib=import("./compiler/execute.rdfx").', "ctx=lib::ctx."]
    truth = [decision(m) for m in range(1 << len(BITS))]
    for start in range(0, 256, 32):
        states = [patch("ctx", START, m) for m in range(start, start + 32)]
        src.append(f"rows{start}=[{','.join(states)}].")
    for mode in ("snapshot", "mutable"):
        src.append(f'p_{mode}=represent(lib::decide,edits:"{mode}",copies:4096).')
        for start in range(0, 256, 32):
            src.append(f"b_{mode}_{start}=packIndex(p_{mode},rows{start}).")
    file = folder / "query.rdfx"
    file.write_text("\n".join(src))
    result = run(binary, file)
    for mode, ops in [("snapshot", [None]), ("mutable", [None, True, False])]:
        p = result["p_" + mode]
        states = reachable_classes(truth, 8, ops)
        assert p["states"] == states
        for start in range(0, 256, 32):
            batch = result[f"b_{mode}_{start}"]
            assert batch["observations"] == truth[start : start + 32]
            assert batch["bytes"] == 4 * p["width"]
        print(mode, states, "states,", p["strategy"], p["width"], "bits per decision")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    with TemporaryDirectory() as tmp:
        sets(binary, Path(tmp))
        query(binary, Path(tmp))
