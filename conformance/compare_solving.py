"""Cross-check M5 through the RDFx CLI with finite sets and exact fractions.

The oracle uses determinants, divisibility and enumeration. No runtime tree,
normalizer, pivot choice, constraint classifier or proof checker is imported.
"""

import argparse
import json
import operator
import subprocess
from fractions import Fraction as Q
from itertools import batched, combinations, islice, product
from math import gcd
from pathlib import Path
from random import Random
from tempfile import TemporaryDirectory


def request(binary: Path, root: Path, statements: list[str]):
    program = root / "oracle.rdfx"
    program.write_text("\n".join(statements))
    output = subprocess.run(
        [binary, "run", "--json", "--checked", program],
        cwd=root.parent,
        text=True,
        capture_output=True,
        timeout=40,
        check=False,
    )
    if output.returncode or output.stderr:
        raise AssertionError((statements[:2], output.stderr))
    return json.loads(output.stdout)


def check_reductions(binary: Path, root: Path):
    cases = list(product(range(-4, 5), range(-3, 4)))
    lines = ["score(x)=(x+1)*(x+1).", "z=score(?x).", "body=z+z+?y/3."]
    for i, (x, y) in enumerate(cases):
        lines += [f"p{i}=reduce(body,x:{x}).", f"r{i}=reduce(p{i},y:{y})."]
    doc = request(binary, root, lines)
    traces = doc["reductions"]
    assert len(traces) == 2 * len(cases)
    for i, (x, y) in enumerate(cases):
        first, second = traces[2 * i : 2 * i + 2]
        assert first["result"]["free"] == ["?y"]
        assert [s["reused"] for s in first["steps"] if s["operation"] == "*"] == [1]
        assert all(s["operation"] != "*" for s in second["steps"])
        assert Q(doc["values"][f"r{i}"]) == 2 * (x + 1) ** 2 + Q(y, 3)
    print(f"Resumed {len(cases)} reductions. Each evaluated the shared product exactly once.")


def status(n: int) -> str:
    return "empty" if n == 0 else "unique" if n == 1 else "finite"


def check_search(binary: Path, root: Path):
    cases = list(product(range(-2, 3), range(-2, 3), range(-3, 4), range(-1, 2)))
    candidates = list(product(range(-3, 4), repeat=2))
    for group in batched(cases, 64):
        lines = [
            f"s{i}=solve((?x in -3..3)&(?y in -3..3)&({a}*?x+{b}*?y=={c})&(?x*?y!={d}))."
            for i, (a, b, c, d) in enumerate(group)
        ]
        values = request(binary, root, lines)["values"]
        for i, (a, b, c, d) in enumerate(group):
            s = values[f"s{i}"]
            expected = [(x, y) for x, y in candidates if a * x + b * y == c and x * y != d]
            got = [(row["?x"], row["?y"]) for row in s["answers"]]
            assert s["complete"] and s["status"] == status(len(expected)), lines[i]
            assert got == expected, (lines[i], got, expected)
    print(
        f"Matched {len(cases)} correlated searches over {len(cases) * len(candidates)} candidate pairs."
    )


def check_intervals(binary: Path, root: Path):
    cases = list(product((-3, -2, 1, 2, 3), range(-4, 5), ("<", "<=", ">", ">="), (-2, 0, 2)))
    for group in batched(cases, 48):
        lines = [
            f"s{i}=solve((?x in Int)&(?x> -5)&(?x<=4)&({a}*?x {op} {b}/2)&(?x!={hole}))."
            for i, (a, b, op, hole) in enumerate(group)
        ]
        values = request(binary, root, lines)["values"]
        for i, (a, b, op, hole) in enumerate(group):
            compare = {"<": operator.lt, "<=": operator.le, ">": operator.gt, ">=": operator.ge}[op]
            expected = [x for x in range(-4, 5) if x != hole and compare(a * x, Q(b, 2))]
            s = values[f"s{i}"]
            if s["status"] == "family":
                f = s["family"]
                assert f["domain"] == "Int" and f["lower"]["inclusive"] and f["upper"]["inclusive"]
                lo, hi = f["lower"]["value"], f["upper"]["value"]
                assert -4 <= lo <= hi <= 4
                got = [x for x in range(lo, hi + 1) if x not in f["excluded"]]
                assert len(expected) > 1
            else:
                assert s["status"] == status(len(expected))
                got = [r["?x"] for r in s["answers"]]
            assert got == expected, (lines[i], expected, got)
    print(f"Matched integer rounding, sign reversal and excluded points in {len(cases)} intervals.")


def determinant(m):
    if len(m) == 1:
        return m[0][0]
    return sum(
        (-1) ** i * x * determinant([r[:i] + r[i + 1 :] for r in m[1:]]) for i, x in enumerate(m[0])
    )


def rank(m):
    """Largest nonzero minor of a small matrix, independent of elimination."""
    if not m:
        return 0
    for n in range(min(len(m), len(m[0])), 0, -1):
        for rows in combinations(m, n):
            for cols in combinations(range(len(m[0])), n):
                if determinant([[r[j] for j in cols] for r in rows]):
                    return n
    return 0


def replay(c, augmented):
    assert c["original"] == augmented
    rows = [list(map(Q, r)) for r in augmented]
    for op in c["operations"]:
        if "swap" in op:
            a, b = op["swap"]
            rows[a], rows[b] = rows[b], rows[a]
        elif "scale" in op:
            k = op["scale"]
            factor = Q(op["factor"])
            assert factor != 0
            rows[k] = [x * factor for x in rows[k]]
        else:
            a, b = op["source"], op["target"]
            assert a != b
            rows[b] = [x + Q(op["factor"]) * y for x, y in zip(rows[b], rows[a], strict=True)]
    assert rows == [list(map(Q, row)) for row in c["reduced"]]
    contradiction = next((i for i, r in enumerate(rows) if not any(r[:-1]) and r[-1]), None)
    assert c["contradictionRow"] == contradiction


def multiply(m, v):
    return [sum(a * Q(x) for a, x in zip(row, v, strict=True)) for row in m]


def check_linear(binary: Path, root: Path):
    totals = {"family": 0, "unique": 0, "empty": 0}
    for width in (2, 3):
        cases = product(product((-2, 0, 1), repeat=width * 2), product((-1, 0, 1), repeat=2))
        for group in batched(cases, 64):
            matrices = [([list(a[:width]), list(a[width:])], list(y)) for a, y in group]
            lines = [
                f"s{i}=solve((matrix({a}) @ ?w) == vec({y}))." for i, (a, y) in enumerate(matrices)
            ]
            values = request(binary, root, lines)["values"]
            for i, (a, y) in enumerate(matrices):
                augmented = [a[j] + [y[j]] for j in range(2)]
                s = values[f"s{i}"]
                r = rank(a)
                kind = "empty" if r < rank(augmented) else "unique" if r == width else "family"
                assert s["status"] == kind and s["complete"], (lines[i], s)
                totals[kind] += 1
                c = s["certificate"]
                assert c["rank"] == r and len(c["pivots"]) == r
                replay(c, augmented)
                if kind == "unique":
                    assert len(s["answers"]) == 1 and multiply(a, s["answers"][0]["?w"]) == y
                if kind == "family":
                    f = s["family"]
                    assert multiply(a, f["origin"]) == y
                    basis = [list(map(Q, row)) for row in f["basis"]]
                    assert rank(basis) == len(basis) == width - r
                    assert all(multiply(a, v) == [0, 0] for v in basis)
    print(
        f"Replayed {sum(totals.values())} rational certificates. Independent minors gave {totals}."
    )


def check_lattices(binary: Path, root: Path):
    cases = list(product(range(-3, 4), range(-3, 4), range(-4, 5)))
    for group in batched(cases, 64):
        lines = [
            f"s{i}=solve((?x in Int)&(?y in Int)&({a}*?x+{b}*?y=={rhs}))."
            for i, (a, b, rhs) in enumerate(group)
        ]
        values = request(binary, root, lines)["values"]
        for i, (a, b, rhs) in enumerate(group):
            s = values[f"s{i}"]
            g = gcd(a, b)
            impossible = rhs % g != 0 if g else rhs != 0
            assert s["status"] == ("empty" if impossible else "family"), (lines[i], s)
            if impossible:
                continue
            f = s["family"]
            x, y = f["origin"]
            assert f["domain"] == "Int" and a * x + b * y == rhs
            assert rank(f["basis"]) == (1 if g else 2)
            if g:
                # The step must be primitive. A nonprimitive multiple would
                # pass substitution checks but silently skip valid answers.
                ((u, v),) = f["basis"]
                assert a * u + b * v == 0 and gcd(u, v) == 1
            else:
                assert abs(determinant(f["basis"])) == 1
    print(f"Matched divisibility and primitive integer families for {len(cases)} equations.")


def check_planes(binary: Path, root: Path):
    """Independently check full row rank pairs of equations in three integer slots."""
    rng = Random(853)

    def cross(u, v):
        return [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]

    def cases():
        while True:
            a = [rng.randint(-10, 10) for _ in range(3)]
            b = [rng.randint(-10, 10) for _ in range(3)]
            if gcd(*cross(a, b)) > 0:
                yield a, b, [rng.randint(-20, 20), rng.randint(-20, 20)]

    def lhs(row):
        return "+".join(f"{c}*?{x}" for c, x in zip(row, "xyz", strict=True))

    families = 0
    for group in batched(islice(cases(), 1024), 32):
        lines = [
            f"r{i}=solve((?x in Int)&(?y in Int)&(?z in Int)&({lhs(a)}=={rhs[0]})&({lhs(b)}=={rhs[1]}))."
            for i, (a, b, rhs) in enumerate(group)
        ]
        values = request(binary, root, lines)["values"]
        for i, (a, b, rhs) in enumerate(group):
            s = values[f"r{i}"]
            # Adding the target as a fourth column preserves the integer
            # lattice exactly when the gcd of all 2x2 minors is unchanged.
            g = gcd(*cross(a, b))
            have = all((x * rhs[1] - y * rhs[0]) % g == 0 for x, y in zip(a, b, strict=True))
            assert s["status"] == ("family" if have else "empty"), (lines[i], s)
            replay(s["certificate"], [a + [rhs[0]], b + [rhs[1]]])
            if have:
                families += 1
                f = s["family"]
                assert multiply([a, b], f["origin"]) == rhs
                assert all(isinstance(x, int) for x in f["origin"])
                (step,) = f["basis"]
                assert gcd(*step) == 1 and multiply([a, b], step) == [0, 0]
    print(
        f"Matched {families} integer lines and {1024 - families} contradictions in 1,024 coupled systems."
    )


def check_routes(binary: Path, root: Path):
    nodes = "abc"
    space = [{v for i, v in enumerate(nodes) if mask & (1 << i)} for mask in range(8)]
    edges = list(product(nodes, repeat=2))

    def decode(xs):
        assert all(x in {f"urn:r:{v}" for v in nodes} for x in xs)
        return frozenset(x[-1] for x in xs)

    count = 0
    for masks in batched(range(512), 32):
        lines = [":: = <urn:r:>.", "edge=pattern(?x,?y) { ?x next ?y. }."]
        expected = {}
        for m in masks:
            pairs = [e for i, e in enumerate(edges) if m & (1 << i)]
            facts = " ".join(f"{x} next {y}." for x, y in pairs)
            lines.extend(
                [
                    f"g{m}=graph {{ {facts} }}.",
                    f"step{m}(s)=union(singleton(a),successors(g{m},s,edge)).",
                    f"least{m}=least(step{m}).",
                    f"all{m}=solve(step{m}(?set)==?set).",
                ]
            )
            # Enumerate models first. Their intersection is the independent
            # least solution for this positive function.
            expected[m] = {
                frozenset(s) for s in space if s == {"a"} | {y for x, y in pairs if x in s}
            }
        values = request(binary, root, lines)["values"]
        for m in masks:
            least = values[f"least{m}"]
            sol = values[f"all{m}"]
            assert decode(least["values"]) == frozenset.intersection(*expected[m]), m
            assert {decode(a["?set"]) for a in sol["answers"]} == expected[m], m
            assert len(sol["answers"]) == len(expected[m])
            seen = set()
            for step in least["rounds"]:
                added = decode(step["added"])
                assert not seen.intersection(added)
                assert added == decode([s["value"] for s in step["supports"]])
                for support in step["supports"]:
                    y = support["value"][-1]
                    if y == "a":
                        assert not seen and not support["path"]
                        continue
                    (edge,) = support["path"]
                    x = edge["from"][-1]
                    assert x in seen and edge["to"][-1] == y and m & (1 << edges.index((x, y)))
                    assert edge["evidence"][0]["steps"][0]["rule"] == "asserted"
                seen.update(added)
            assert seen == decode(least["values"])
            count += len(expected[m])
    print(
        f"Matched {count} fixed points, least sets and derivation paths over all 512 three-node graphs."
    )


def check_guards(binary: Path, root: Path):
    lines = []
    for i in range(25):
        k = i - 12
        # Factorization by (x-k) is valid precisely when the pole is removed.
        eq = f"((x*x-{k * k})/(x-({k}))==x+({k}))"
        lines.extend(
            [
                f"unsafe{i}=forall(Rational,x=>{eq}).",
                f"safe{i}=forall(Rational,x=>(x!={k}) implies {eq}).",
                f"rule{i}=orient(prove(safe{i}),forward).",
                f"apply{i}=simplify((?n*?n-{k * k})/(?n-({k})),rule{i}).",
                f"result{i}=reduce(apply{i},n:{k + 1}).",
            ]
        )
    values = request(binary, root, lines)["values"]
    for i in range(25):
        k = i - 12
        assert values[f"safe{i}"]["status"] == "proven"
        assert values[f"unsafe{i}"]["status"] == "refuted"
        assert values[f"unsafe{i}"]["counterexample"] == {"x": k}
        assert values[f"result{i}"] == 2 * k + 1
    print("Matched 25 guarded rewrites and the 25 counterexamples hidden by cancellation.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve(strict=True)
    with TemporaryDirectory(prefix="rdfx-m5-") as tmp:
        root = Path(tmp)
        check_reductions(binary, root)
        check_guards(binary, root)
        check_intervals(binary, root)
        check_search(binary, root)
        check_lattices(binary, root)
        check_planes(binary, root)
        check_routes(binary, root)
        check_linear(binary, root)
