"""Check M7 via the CLI using sets, direct sums and Gaussian integers."""

import argparse
import json
import subprocess
from itertools import batched, product
from pathlib import Path
from random import Random
from tempfile import TemporaryDirectory


def run(binary: Path, folder: Path, statements: list[str]):
    source = folder / "plan.ebo"
    source.write_text("\n".join(statements))
    result = subprocess.run(
        [binary, "run", "--checked", "--json", source],
        cwd=folder.parent,
        timeout=40,
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode or result.stderr:
        raise AssertionError((result.stderr, statements[:2]))
    return json.loads(result.stdout)["values"]


def binary_inputs(binary: Path, root: Path):
    comparisons = 0
    for batch in batched(product([False, True], repeat=9), 32):
        lines = []
        for i, case in enumerate(batch):
            a = json.dumps([case[:3]])
            b = json.dumps([case[3:5], case[5:7], case[7:]])
            lines.extend(
                [
                    f"a{i}=weighted([0],[1,2,3],{a},Boolean).",
                    f"b{i}=weighted([1,2,3],[4,5],{b},Boolean).",
                    f"support{i}=comparePlans(a{i},b{i},Boolean).",
                    f"count{i}=comparePlans(a{i},b{i},Natural).",
                    f"works{i}=comparePlans(asNat(a{i}),asNat(anyOver([4,5],b{i})),Natural).",
                ]
            )
        values = run(binary, root, lines)
        for i, case in enumerate(batch):
            authored = {w for w in range(3) if case[w]}
            topics = [{w for w in range(3) if case[3 + 2 * w + t]} for t in range(2)]
            witnesses = [authored & group for group in topics]
            for field, expected in (
                ("support", [[bool(w) for w in witnesses]]),
                ("count", [[len(w) for w in witnesses]]),
                ("works", [len(set.union(*witnesses))]),
            ):
                value = values[field + str(i)]
                assert value["entries"] == expected, (field, case)
                assert type(value["missing"]) is (bool if field == "support" else int)
                plans = value["plans"]
                assert sum(p["selected"] for p in plans) == 1
                assert len(plans) == 5
                assert all(p["legal"] and len(p["measuredNs"]) == 1 for p in plans)
                comparisons += len(plans)
    print(
        f"All 512 incidence pairs matched sets for three observations across {comparisons} kernel runs."
    )


def rdf_paths(binary: Path, root: Path):
    # A hidden key can carry multiple topics. Additional end nodes challenge
    # projection. Repeated Turtle occurrences do not multiply a set-valued path.
    rng = Random(722)
    people = ["u2", "u0", "u1"]
    topics = ["t1", "t0"]
    works = [f"w{i}" for i in range(12)]
    triples = set()
    for w, p in product(works, people + ["extra"]):
        if rng.random() < 0.45:
            triples.add((p, "wrote", w))
            triples.add((w, "author", p))
    for w, t in product(works, topics + ["outside"]):
        if rng.random() < 0.5:
            triples.add((w, "has", t))
            triples.add((t, "about", w))
    ttl = [f":{a} :{p} :{b} ." for a, p, b in sorted(triples)]
    (root / "graph.ttl").write_text("@prefix : <urn:test:> .\n" + "\n".join(ttl + ttl[:10]))
    lines = [
        ":: = <urn:test:>.",
        'ctx=snapshot(load("graph.ttl")).',
        "rows=[u2,u0,u1].",
        "cols=[t1,t0].",
    ]
    for i, (left, right) in enumerate(
        product(
            ["?x { wrote ?w }.", "?w { author ?x }."],
            ["?w { has ?y }.", "?y { about ?w }."],
        )
    ):
        lines.extend(
            [
                f"p{i}=pattern(?x,?y) {{ {right} {left} }}.",
                f"q{i}=match(ctx,p{i}).",
                f"r{i}=tabulate(ctx,p{i},rows,cols,Provenance).",
                f"b{i}=tabulate(ctx,p{i},rows,cols,Boolean,optimize:false).",
            ]
        )
    values = run(binary, root, lines)
    expected = {
        (i, j, "urn:test:" + w)
        for (i, p), (j, t), w in product(enumerate(people), enumerate(topics), works)
        if (p, "wrote", w) in triples and (w, "has", t) in triples
    }
    support = {(i, j) for i, j, _ in expected}
    for k in range(4):
        paths = values[f"r{k}"]["paths"]
        actual = [
            (entry["row"], entry["column"], p["via"]) for entry in paths for p in entry["witnesses"]
        ]
        assert len(actual) == len(expected) and set(actual) == expected
        truth = values[f"b{k}"]["entries"]
        pairs = values[f"q{k}"]["keys"]
        for i, j in product(range(len(people)), range(len(topics))):
            present = ["urn:test:" + people[i], "urn:test:" + topics[j]] in pairs
            assert truth[i][j] is present and present == ((i, j) in support)
    print(
        f"All four edge orientations retained {len(expected)} exact private RDF keys with their output coordinates."
    )


def weighted(binary: Path, root: Path):
    rng = Random(724)
    dims = list(product([1, 2, 4], [1, 3, 7], [1, 2, 4], [1, 2, 5]))
    for group in batched(dims, 16):
        lines = []
        expected = []
        for i, (m, k, n, r) in enumerate(group):

            def table(h: int, w: int):
                return [[rng.randrange(7) for _ in range(w)] for _ in range(h)]

            a, b, x = table(m, k), table(k, n), table(r, n)
            rows, mid, cols = (list(range(d)) for d in (m, k, n))
            vectors = ",".join(f"keyed({cols},{v})" for v in x)
            lines.extend(
                [
                    f"a{i}=weighted({rows},{mid},{a},Natural).",
                    f"b{i}=weighted({mid},{cols},{b},Natural).",
                    f"v{i}=comparePlans(a{i},b{i},Natural).",
                    f"d{i}=applyMany(a{i},b{i},[{vectors}]).",
                    f"e{i}=applyMany(a{i},b{i},[{vectors}],optimize:false).",
                ]
            )
            matrix = [
                [sum(a[u][w] * b[w][t] for w in range(k)) for t in range(n)] for u in range(m)
            ]
            results = [
                [
                    sum(a[u][w] * b[w][t] * v[t] for w, t in product(range(k), range(n)))
                    for u in range(m)
                ]
                for v in x
            ]
            expected.append((matrix, results, m * k * n + r * m * n < r * (m * k + k * n)))
        values = run(binary, root, lines)
        for i, (matrix, results, cache) in enumerate(expected):
            assert values[f"v{i}"]["entries"] == matrix
            for mode in ("d", "e"):
                plan = values[f"{mode}{i}"]
                assert plan["cached"] is (mode == "d" and cache)
                assert [o["entries"] for o in plan["outputs"]] == results
    print(
        f"{len(dims)} weighted batches matched direct triple sums with and without reassociation."
    )


def complex_text(z: complex):
    a, b = int(z.real), int(z.imag)
    if not b:
        return a
    imag = ("" if abs(b) == 1 else str(abs(b))) + "i"
    return (str(a) if a else "") + ("-" if b < 0 else "+" if a else "") + imag


def gaussian(binary: Path, root: Path):
    # Products of these small Gaussian integers are exactly representable in
    # binary64. No division or numerical rank estimate enters the oracle.
    rng = Random(729)

    def number():
        return complex(rng.randint(-3, 3), rng.randint(-3, 3))

    def pair():
        return [number(), number()]

    def vector(xs: list[complex]):
        return "[" + ",".join(f"({int(z.real)}+({int(z.imag)})*i)" for z in xs) + "]"

    for _ in range(4):
        lines = []
        expected = []
        for i in range(16):
            a, b = pair(), pair()
            while a[0] * b[1] == a[1] * b[0] or not any(z.imag for z in a + b):
                a, b = pair(), pair()
            x, y = pair(), pair()
            lines.extend(
                [
                    f"A{i}=matrix([{vector(a)},{vector(b)}]).",
                    f"x{i}=vec({vector(x)}).",
                    f"y{i}=vec({vector(y)}).",
                    f"v{i}=A{i} @ x{i}.",
                    f"l{i}=inner(v{i},y{i}).",
                    f"r{i}=inner(x{i},adjoint(A{i}) @ y{i}).",
                    f"g{i}=pullback(A{i},y{i}).",
                    f"s{i}=solve((A{i} @ ?w) == v{i}).",
                    f"inv{i}=inverse(A{i}) @ v{i}.",
                ]
            )
            forward = [row[0] * x[0] + row[1] * x[1] for row in (a, b)]
            back = [a[j].conjugate() * y[0] + b[j].conjugate() * y[1] for j in range(2)]
            lhs = forward[0].conjugate() * y[0] + forward[1].conjugate() * y[1]
            expected.append(
                (list(map(complex_text, x)), list(map(complex_text, back)), complex_text(lhs))
            )
        values = run(binary, root, lines)
        for i, (x, g, lhs) in enumerate(expected):
            assert values[f"l{i}"] == values[f"r{i}"] == lhs
            assert values[f"g{i}"] == g
            assert values[f"s{i}"]["answers"] == [{"?w": x}]
            assert values[f"inv{i}"] == x
    print(
        "64 invertible complex systems matched independent inner products, pullbacks and exact input recovery."
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    with TemporaryDirectory() as tmp:
        for check in (binary_inputs, rdf_paths, weighted, gaussian):
            check(binary, Path(tmp))


if __name__ == "__main__":
    main()
