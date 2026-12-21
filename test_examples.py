"""Check every example and independently calculate selected reference answers."""

import json
import math
import re
import unittest
from itertools import product
from pathlib import Path
from typing import Any

from lark import Token, Tree

from grammar import parse

ROOT = Path(__file__).parent / "examples"
DATA = {
    "data.rdfx",
    "names/defaults.rdfx",
    "neural/frame.rdfx",
    "ui/cards.rdfx",
    "ui/hypotheses.rdfx",
}
ERRORS = {
    "binding": "Use ==",
    "capture": "inside a pattern",
    "class-union": "Unexpected token",
    "colon": "Unexpected token",
    "comparison": "Unexpected token",
    "graph-hole": "Unexpected token",
    "outputs": "Duplicate output",
    "separator": "Unexpected token",
}


def example(name):
    return parse((ROOT / name).read_text(encoding="utf-8"))


def literal(node: Token | Tree) -> Any:
    """Read just the static names, numbers and lists used by these fixtures."""
    if isinstance(node, Token):
        assert node.type == "NUMBER"
        return json.loads(str(node))
    if node.data == "ref":
        return str(node.children[0])
    if node.data in ("list_expr", "collection"):
        return [literal(child) for child in node.children]
    raise AssertionError(f"Expected a literal fixture, got {node}")


def constants(name) -> dict[str, Any]:
    return {
        literal(d.children[0]): d.children[-1]
        for d in example(name).find_data("definition")
        if isinstance(d.children[0], Tree) and d.children[0].data == "ref"
    }


class ExampleTests(unittest.TestCase):
    def test_all_sources_and_their_index(self):
        index = (ROOT / "README.md").read_text(encoding="utf-8")
        indexed = set(re.findall(r"\]\(([^)]+\.rdfx)\)", index))
        paths = sorted(ROOT.rglob("*.rdfx"))
        self.assertEqual(indexed, {p.relative_to(ROOT).as_posix() for p in paths})
        self.assertEqual(set(ERRORS), {p.stem for p in (ROOT / "invalid").glob("*.rdfx")})
        for path in paths:
            name = path.relative_to(ROOT).as_posix()
            text = path.read_text(encoding="utf-8")
            with self.subTest(name=name):
                if name.startswith("invalid/"):
                    with self.assertRaisesRegex(SyntaxError, "^2:[0-9]+ .*" + ERRORS[path.stem]):
                        parse(text)
                    continue
                program = parse(text)
                if name.startswith("data/") or name in DATA:
                    self.assertEqual(parse(text, "dataset").children, program.children)
                else:
                    with self.assertRaises(SyntaxError):
                        parse(text, "dataset")

    def test_local_dependencies(self):
        for path in ROOT.rglob("*.rdfx"):
            if path.parent.name == "invalid":
                continue
            tree = parse(path.read_text(encoding="utf-8"))
            self.assertFalse(list(tree.find_data("import_stmt")), path)
            for declaration in tree.find_data("namespace"):
                iri = declaration.children[-1]
                assert isinstance(iri, Token)
                self.assertEqual(iri.type, "IRI", path)
            for node in tree.find_data("import_value"):
                source = json.loads(str(node.children[0]))
                if source.startswith("https://"):
                    self.assertEqual(source, "https://example.invalid/review/policy.rdfx")
                    continue
                target = (path.parent / source).resolve()
                self.assertTrue(target.is_relative_to(ROOT.resolve()))
                example(target)
                self.assertEqual(target.suffix, ".rdfx")
            for call in tree.find_data("call"):
                head = call.children[0]
                if isinstance(head, Tree) and head.data == "ref" and literal(head) == "load":
                    target = path.parent / json.loads(str(call.children[1]))
                    expected = {
                        "dataset.rdfx": "data.rdfx",
                        "exchange.rdfx": "data/program.rdfx",
                        "messages.rdfx": "neural/frame.rdfx",
                        "reports.rdfx": "data.rdfx",
                        "scoped.rdfx": "data/ontology.rdfx",
                    }.get(path.name, "review.ttl")
                    self.assertEqual(target.resolve(), (ROOT / expected).resolve())
                    self.assertTrue(target.is_file())

    def test_frame_and_matrix_use_the_same_coordinates(self):
        frame = {
            literal(f.children[0]): f.children[1]
            for f in example("neural/frame.rdfx").find_data("field")
        }
        constants_by_name = constants("math/matrix.rdfx")
        people, topics = literal(frame["nn::axes"])
        self.assertEqual(people, literal(constants_by_name["people"]))
        self.assertEqual(topics, literal(constants_by_name["topics"]))
        matrix = literal(frame["nn::values"])
        self.assertEqual(literal(frame["nn::version"]), 1)
        self.assertEqual(literal(frame["nn::dimensions"]), [len(people), len(topics)])
        self.assertEqual(len(frame["nn::mask"].children), len(people))
        self.assertEqual(literal(frame["nn::revision"]), "weights3")
        self.assertEqual(literal(frame["nn::forwardFrame"]), "frame7")
        self.assertEqual(matrix, literal(constants_by_name["M"].children[1]))
        weights = literal(constants_by_name["forward"].children[1].children[1])
        self.assertEqual(
            [sum(a * b for a, b in zip(row, weights, strict=True)) for row in matrix], [5, 3, 3, 3]
        )
        self.assertEqual(matrix[1], matrix[3])
        self.assertEqual(list(map(sum, matrix)), [3, 2, 2, 2])

    def test_axis_order_and_gradient_routing(self):
        axes = constants("neural/axes.rdfx")
        f, g = (
            dict(zip(*map(literal, axes[k].children[1:]), strict=True))
            for k in ("features", "incoming")
        )
        self.assertEqual(sum(a * b for a, b in zip(f.values(), g.values(), strict=True)), 4)
        self.assertEqual(sum(f[k] * g[k] for k in f), 5)
        data = constants("neural/routing.rdfx")
        sent, route, full, grad = (literal(data[k]) for k in ("sent", "route", "full", "incoming"))
        self.assertEqual([sent[i] for i in route], full)
        result = [0] * len(sent)
        for i, x in zip(route, grad, strict=True):
            result[i] += x
        self.assertEqual(result, [1, 9])

    def test_attention_counterexamples(self):
        data = constants("neural/attention.rdfx")
        for key, target in (("equalMass", 5), ("moreLeft", 3.5)):
            a, left, b, right = map(literal, data[key].children[1:])
            x, y = (literal(data[k].children[2])[0] for k in (left, right))
            self.assertEqual((a * x + b * y) / (a + b), target)
        stable = constants("neural/stable.rdfx")["result"]
        _, left, x, right, y = stable.children
        logs = [literal(n.children[1])[0] for n in (left, right)]
        weights = [math.exp(n - max(logs)) for n in logs]
        self.assertAlmostEqual(max(logs) + math.log(sum(weights)), 1000 + math.log(2))
        self.assertEqual((weights[0] * literal(x) + weights[1] * literal(y)) / sum(weights), 5)
        shards = constants("neural/top-two.rdfx")

        def pairs(key):
            return list(zip(*map(literal, shards[key].children[1:]), strict=True))

        def mean(key):
            top = sorted(pairs(key) + pairs("other"), reverse=True)[:2]
            return sum(v for _, v in top) / 2

        self.assertEqual([mean("a"), mean("b")], [0.5, 0])

    def test_finite_observations(self):
        keys = literal(constants("compiler/observations.rdfx")["keys"])
        worlds = list(product((0, 1), repeat=len(keys)))
        sizes = []
        for choices in ((None,), (None, 1), (None, 1, 0)):
            edits = list(product(choices, repeat=len(keys)))

            def outcomes(state, edits=edits):
                return tuple(
                    sum(x if e is None else e for x, e in zip(state, edit, strict=True)) <= 1
                    for edit in edits
                )

            sizes.append(len({outcomes(s) for s in worlds}))
        self.assertEqual(sizes, [2, 6, 16])
