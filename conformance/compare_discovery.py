"""Reconstruct M10 certificates with independent set, SPARQL and rational oracles."""

import argparse
import ast
import json
import operator
import subprocess
from fractions import Fraction as F
from itertools import combinations_with_replacement, product
from pathlib import Path
from tempfile import TemporaryDirectory

from conformance.affine import Row, Span, apply, synthesize
from conformance.check_review import BO, EXAMPLES, FACTS, FELLOW, GRAPHS, LOGIC, TYPE, X, sparql
from conformance.model import Context


def matrix(rows):
    return tuple(tuple(map(F, row)) for row in rows)


def count_cases(run, folder):
    # Replay real M4 materialization and explicit alias projection for each
    # assertion graph. Reuse neither the symbolic coefficient DP nor edit code.
    keys = ["west", "lab", "east", "north"]
    src = [
        f":: = <{X}>.",
        "owl:: = <http://www.w3.org/2002/07/owl#>.",
        "same = graph {west owl::sameAs lab.}.",
        "check(g) = count(objects(g, bo, employer)) <= 1.",
        "domain = [west,lab,east,north].",
    ]
    for mask in range(16):
        statements = " ".join(f"bo employer {k}." for i, k in enumerate(keys) if mask & 1 << i)
        src += [
            f"g{mask} = same | graph {{ {statements} }}.",
            f"v{mask} = materialize(g{mask}, owlRL).",
            f"a{mask} = [check(g{mask}),check(v{mask}),check(canonicalize(v{mask}))].",
        ]
    modes = ["snapshot", "insert", "mutable"]
    for view, profile in enumerate(["asserted", "owlSameAs", "alias"]):
        aliases = ",sameAs:[[west,lab]]" if view else ""
        for mode, policy in enumerate(modes):
            src.append(
                f'p{view}{mode}=discover(check,domain,edits:"{policy}",view:"{profile}"{aliases}).'
            )
    path = folder / "employer.rdfx"
    path.write_text("\n".join(src))
    out = run(path)

    def visible(mask, view):
        values = {k for i, k in enumerate(keys) if mask & 1 << i}
        if values & {"west", "lab"}:
            if view == 1:
                values.update({"west", "lab"})
            elif view == 2:
                values.difference_update({"west", "lab"})
                values.add("west")
        return len(values) <= 1

    for view, expected in enumerate([(2, 6, 16), (2, 4, 16), (2, 5, 16)]):
        goal = tuple(int(visible(mask, view)) for mask in range(16))
        assert tuple(int(out[f"a{i}"][view]) for i in range(16)) == goal
        for mode, count in enumerate(expected):
            plan = out[f"p{view}{mode}"]
            assert plan["authority"] == "none" and plan["status"] == "verified"
            assert plan["relation"] == [X + "bo", X + "employer"]
            assert plan["keys"] == [X + k for k in keys]
            assert plan["bits"] == (count - 1).bit_length()
            operations = {}
            for i, k in enumerate(keys):
                if mode:
                    operations["add", X + k] = tuple(m | 1 << i for m in range(16))
                if mode == 2:
                    operations["remove", X + k] = tuple(m & ~(1 << i) for m in range(16))
            ref = synthesize((goal,), {str(op): e for op, e in operations.items()})
            assert len(ref.states) == count == plan["states"]
            assert plan["dimensions"] == len(ref.basis) - 1
            labels = list(map(tuple, plan["operations"]))
            assert set(labels) == set(operations) and len(labels) == len(operations)
            linear = plan["linear"]
            basis = matrix(linear["basis"])
            minor = Span()
            for row in basis:
                assert minor.add(tuple(row[i] for i in linear["minor"]))
            assert len(minor.rows) == len(ref.basis)
            assert len(linear["origins"]) == len(basis) - 1
            states = plan["classes"]
            encodings: list[Row] = [(1, *s["code"]) for s in states]
            assert len(set(encodings)) == len(states) == count
            points = []
            for mask in range(16):
                monomials = tuple(int((m & mask) == m) for m in range(16))
                encoded = apply(basis, monomials)
                points.append(encoded)
                assert apply(matrix([linear["decoder"]]), encoded) == (goal[mask],)
                assert states[encodings.index(encoded)]["answer"] == goal[mask]
                for k, word in enumerate(linear["origins"], 1):
                    x = mask
                    for op in word:
                        x = operations[tuple(op)][x]
                    assert encoded[k] == goal[x]
            assert set(points) == set(encodings)
            for mask, code in enumerate(points):
                state = encodings.index(code)
                for col, operation in enumerate(labels):
                    future = points[operations[operation][mask]]
                    assert apply(matrix(linear["updates"][col]), code) == future
                    assert plan["transitions"][state][col] == encodings.index(future)
    substitution = run(EXAMPLES / "compiler/replacement.rdfx")
    assert substitution["now"] and not substitution["later"]
    assert substitution["separation"]["edits"] == [["add", X + "west"]]
    assert substitution["separation"]["answers"] == [True, False]
    print(
        "9 observer contracts matched exact rank, column classes and every one-step update. All 48 M4 graph answers matched."
    )


def check_six_keys(run):
    # Compute an independent observation table by closing functions on
    # the concrete sets under every single-key insertion and removal.
    out = run(EXAMPLES / "compiler/rank.rdfx")
    plan = out["plan"]
    assert out["before"] == [1, 0] and out["after"] == ["1/2", 0]
    groups = [0b000111, 0b011000, 0b100000]
    masks = range(64)
    goal = tuple(int(sum(g.bit_count() for g in groups if g & m) == 3) for m in masks)
    updates = {}
    for i in range(6):
        updates[f"add{i}"] = tuple(m | (1 << i) for m in masks)
        updates[f"remove{i}"] = tuple(m & ~(1 << i) for m in masks)
    reference = synthesize((goal,), updates)
    assert len(reference.states) == plan["states"] == 64 and plan["bits"] == 6
    assert len(reference.basis) - 1 == plan["dimensions"] == 42
    linear = plan["linear"]
    basis = matrix(linear["basis"])
    # The three-group product cancels. All monomials that touch at most
    # two groups appear, including the constant.
    columns = {j for j in masks if sum(bool(g & j) for g in groups) <= 2}
    assert columns == set(linear["minor"]) and len(columns) == len(basis)
    rank = Span()
    for row in basis:
        assert rank.add(row)
        assert all(not row[j] for j in masks if j not in columns)
    # Compare the actual retained observations by their edit labels.
    for mask in masks:
        encoded = apply(basis, tuple(int(m & mask == m) for m in masks))
        assert apply(matrix([linear["decoder"]]), encoded) == (goal[mask],)
        for i, word in enumerate(linear["origins"], 1):
            state = mask
            for op, key in word:
                state = updates[op + str(plan["keys"].index(key))][state]
            assert encoded[i] == goal[state]
    print("Six-key alias case matched 64 states, 42 coordinates and both correlated mixtures.")


def check_choice(run, folder):
    file = folder / "choice.rdfx"
    # Deliberately omit the human-provided 'extra' and the example mixtures.
    file.write_text(
        "loop(h)(input)=h(h(input)).\n"
        + "\n".join(f"s{n}=discoverChoice(loop,{n})." for n in (2, 3, 4))
    )
    reports = run(file)
    for n, size in [(2, 3), (3, 12), (4, 24)]:
        p = reports[f"s{n}"]
        assert p["dimensions"] == size
        functions = list(product(range(n), repeat=n))
        assert functions == list(map(tuple, p["functions"]))

        def answers(f, n=n):
            return tuple(
                int(y == value) for value in [*f, *(f[f[x]] for x in range(n))] for y in range(1, n)
            )

        basis = matrix(p["basis"])
        decoder = matrix(p["decoder"])
        minor = Span()
        assert len(basis) == len(p["minor"]) == size + 1
        assert all(minor.add(tuple(row[j] for j in p["minor"])) for row in basis)
        for origin, row in zip(p["origins"], basis, strict=True):
            if origin is None:
                assert set(row) == {1}
                continue
            for f, entry in zip(functions, row, strict=True):
                x = origin["input"]
                for _ in range(origin["uses"]):
                    x = f[x]
                assert entry == int(x == origin["output"])
        for function, column in zip(functions, zip(*basis, strict=True), strict=True):
            assert apply(decoder, column) == answers(function)
        left, right = ({i: F(k) for i, k in p["collision"][key]} for key in ("left", "right"))

        def average(mixture, decoder=decoder, basis=basis, functions=functions):
            assert sum(mixture.values()) == 1 and min(mixture.values()) > 0
            return apply(
                decoder, apply(basis, tuple(mixture.get(i, 0) for i in range(len(functions))))
            )

        a, b = average(left), average(right)
        assert a[: n * (n - 1)] == b[: n * (n - 1)] and a != b
        if n == 2:
            assert basis[-1] == tuple(f[0] * f[1] for f in functions)
            for nums in product(range(9), repeat=4):
                if sum(nums) == 8:
                    weights = tuple(F(k, 8) for k in nums)
                    assert apply(decoder, apply(basis, weights)) == apply(
                        tuple(zip(*map(answers, functions), strict=True)), weights
                    )
    print(
        "Shared-choice decoders agreed on 287 functions and 165 mixtures. Replayed three separating pairs."
    )


def check_query(run):
    out = run(EXAMPLES / "compiler/contract.rdfx")
    p = out["observed"]
    axes = [
        (X + "q", X + "optedIn", BO[0]),
        (X + "q", X + "topic", X + "graphs"),
        (X + "q", X + "topic", X + "logic"),
        (BO[1], X + "author", BO[0]),
        GRAPHS,
        LOGIC,
        (BO[0], TYPE, X + "Fellow"),
        FELLOW,
    ]
    assert [tuple(b["triple"]) for b in p["bits"]] == axes
    answers = []
    for mask in range(256):
        triples = tuple(t for t in FACTS if t not in axes or mask & (1 << axes.index(t)))
        count = sum(k[:2] == BO for k in sparql(Context(triples, "subclass")))
        assert count == p["witnesses"][mask]
        answers.append(bool(count))
    assert p["accepted"] == [m for m, v in enumerate(answers) if v]
    assert p["reuse"] == {
        "mask": 255,
        "one": 2,
        "two": 4,
        "preservesWitnesses": False,
        "sameMembership": True,
    }
    assert p["independentHalves"] == {"exact": "7/256", "clippedRelu": "0"}
    for name, questions, unknown in [("partial", 15, 39), ("observed", 20, 0)]:
        learn = out[name]["learning"]
        assert len(learn["questions"]) == questions and learn["candidateCorrect"] == 256
        positive = set()
        negative = set()
        for mask, label in learn["questions"]:
            assert mask not in positive | negative and label == answers[mask]
            if label:
                positive.update(k for k in range(256) if k & mask == mask)
            else:
                negative.update(k for k in range(256) if k & mask == k)
        missing = set(range(256)) - positive - negative
        assert len(missing) == unknown and sorted(missing) == learn["unresolved"]
        assert positive.isdisjoint(negative)
    assert p["learning"]["positive"] == [219, 237]
    assert p["learning"]["negative"] == [127, 191, 207, 221, 235, 247, 249, 254]
    for policy, expected in zip(p["policies"], ["8", "7/2", "261/128"], strict=True):
        steps = {(s["known"], s["bits"], s["left"]): s for s in policy["nodes"]}
        counts = []
        for mask, answer in enumerate(answers):
            known = 0
            for remaining in range(policy["rounds"], -1, -1):
                s = steps[known, known & mask, remaining]
                if s["answer"] is not None:
                    assert s["answer"] == answer
                    counts.append(known.bit_count())
                    break
                assert (
                    s["batch"] and s["batch"] & known == 0 and not (s["batch"] & ~policy["allowed"])
                )
                known |= s["batch"]
            else:
                raise AssertionError("round bound exceeded")
        assert F(sum(counts), 256) == F(policy["expectedReads"]) == F(expected)
        assert max(counts) == policy["worst"] == 8
    print("256 independent SPARQL cases, all boundary questions and 768 policy replays agreed.")


def evaluate(tree, env):
    # Never eval a returned program. Recognize only the advertised grammar.
    if isinstance(tree, ast.BinOp):
        op = {
            ast.Add: operator.add,
            ast.Sub: operator.sub,
            ast.Mult: operator.mul,
            ast.Div: operator.truediv,
        }
        return op[type(tree.op)](evaluate(tree.left, env), evaluate(tree.right, env))
    if isinstance(tree, ast.Name):
        return env[tree.id]
    if isinstance(tree, ast.Constant) and tree.value in (0, 1):
        return F(tree.value)
    raise ValueError("unknown grammar")


def check_pools(run):
    pool = run(EXAMPLES / "neural/attention.rdfx")["summary"]
    assert pool["search"]["completeLevels"] == [5, 32, 230, 2157]
    assert pool["plan"]["merge"] == ["+", "+"] and pool["plan"]["decoder"] == "x/y"
    trees = [ast.parse(s, mode="eval").body for s in pool["plan"]["encoder"]]

    def mean(items):
        return sum(w * v for w, v in items) / sum(w for w, _ in items)

    def encode(items):
        env = {"m": mean(items), "p": mean((*items, (1, 0))), "q": mean((*items, (1, 1)))}
        return [evaluate(t, env) for t in trees]

    collision = pool["meanOnlyCollision"]
    tokens = matrix(pool["search"]["tokens"])
    partner = tokens[collision["partner"]]
    assert len(set(collision["merged"])) == 2
    for token_id, merged in zip(collision["tokens"], collision["merged"], strict=True):
        token = tokens[token_id]
        assert mean([token]) == F(collision["local"])
        assert mean([token, partner]) == F(merged)
    scale = F(pool["plan"]["scale"])
    assert scale != 0
    held = list(product([F(1, 3), F(4), F(7, 2)], [-7, 2, 5]))
    cases = 0
    for word in combinations_with_replacement(held, 4):
        for cut in range(1, 4):
            a, b = encode(word[:cut]), encode(word[cut:])
            assert a[1] == scale * sum(w for w, _ in word[:cut])
            assert b[1] == scale * sum(w for w, _ in word[cut:])
            assert (a[0] + b[0]) / (a[1] + b[1]) == mean(word)
            cases += 1
    print(
        f"Both discovered scalar expressions reconstructed all {cases} held rational pool merges."
    )
    top = run(EXAMPLES / "neural/top-two.rdfx")
    comparison = top["comparison"]
    assert (
        [F(n) for n in comparison["shortcut"]["merged"]]
        == [F(top["x"]), F(top["y"])]
        == [F(1, 2), 0]
    )
    assert comparison["shortcut"]["status"] == "refuted"
    for family in comparison["rejections"]:
        for failure in family:
            desc, pair = failure["layout"], failure["counterexample"]

            def observe(items, desc=desc, pair=pair):
                first = sorted(items, key=lambda t: (-t[1], t[0]))[: desc["capacity"]]
                wire = [
                    [
                        v if tag in desc["fields"] else 0
                        for v, tag in zip(t, ("ordinal", "score", "value"), strict=True)
                    ]
                    for t in first
                ]
                assert wire == pair["wire"]
                winners = sorted(items + pair["right"], key=lambda t: (-t[1], t[0]))[:2]
                return (
                    [t[0] for t in winners] if desc["fetchValues"] else [sum(t[2] for t in winners)]
                )

            assert observe(pair["left"]) != observe(pair["alternative"])
    assert sum(map(len, comparison["rejections"])) == 34
    print("Replayed the score-only collision and all 34 rejected top-two layouts.")
    check_layouts(comparison)


def check_layouts(comparison):
    # Rebuild the two selected protocols from the disclosed fields. The
    # receiver gets the packets in every order. Stable ties use global IDs.
    from itertools import permutations

    totals = dict.fromkeys(("oneRound", "twoRounds", "all"), 0)
    allocations = 0
    for size in range(7):
        data = [{"ordinal": i, "score": (7 * i + 3) % 3, "value": 4 - 3 * i} for i in range(size)]
        reference = sorted(data, key=lambda t: -t["score"])[:2]
        for assignment in product(range(3), repeat=size):
            allocations += 1
            totals["all"] += size * 24
            for name in ("oneRound", "twoRounds"):
                layout = comparison[name]
                messages = []
                for j in range(3):
                    shard = [t for t in data if assignment[t["ordinal"]] == j]
                    best = sorted(shard, key=lambda t: -t["score"])[: layout["capacity"]]
                    messages.append([{k: t[k] for k in layout["fields"]} for t in best])
                    totals[name] += len(best) * len(layout["fields"]) * 8
                if layout["fetchValues"]:
                    totals[name] += 16 * len(reference)
                for order in permutations(messages):
                    candidates = [entry for message in order for entry in message]
                    selected = sorted(candidates, key=lambda t: (-t["score"], t["ordinal"]))[:2]
                    if layout["fetchValues"]:
                        selected = [dict(t, value=data[t["ordinal"]]["value"]) for t in selected]
                    assert selected == reference
    assert allocations == comparison["audit"]["partitions"] == 1093
    assert totals == comparison["audit"]["payloadBytes"]
    print(f"Both selected layouts matched {allocations} allocations in all six receive orders.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    with TemporaryDirectory() as work:

        def run(path):
            return json.loads(
                subprocess.check_output(
                    [binary, "run", "--json", "--checked", path], cwd=work, timeout=60
                )
            )["values"]

        count_cases(run, Path(work))
        check_six_keys(run)
        check_choice(run, Path(work))
        check_query(run)
        check_pools(run)
