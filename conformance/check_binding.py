"""A host supplies the connections. No imports or user-defined calls run."""

import unittest
from collections import Counter
from dataclasses import replace

from conformance.check_review import BO, EXAMPLES, FACTS, GRAPHS, LOGIC, SOURCE, X, observations
from conformance.model import Context, Query, View, instantiate, pattern_in, vocabulary
from grammar import parse


def project(q, *names):
    if not set(names) <= set(q.outputs) or q.promises:
        raise ValueError("only visible outputs of plain patterns can be projected here")
    return replace(q, outputs=names)


def connect(*parts):
    """Wire only equal public ports. Give each use fresh private slots."""
    if any(p.promises for p in parts):
        raise ValueError("need an obligation-preserving composition")
    names = tuple(dict.fromkeys(x for p in parts for x in p.outputs))
    atoms = []
    for i, part in enumerate(parts):
        # @ cannot appear inside a source variable. Nested applications keep
        # their original name inside this instance prefix.
        renames = {v: f"?@{i}{v}" for v in part.variables if v not in part.outputs}
        for s, p, o in part.atoms:
            atoms.append((renames.get(s, s), p, renames.get(o, o)))
    return Query(names, tuple(atoms))


def body(filename, name, **captures):
    source = (EXAMPLES / "queries" / filename).read_text()
    tree = parse(source)
    for d in tree.find_data("definition"):
        head, expr = d.children
        if head.data == "call":
            head = head.children[0]
        if head.children == [name] and expr.data == "pattern":
            return instantiate(source, expr, vocabulary(tree), captures)
    raise ValueError("expected a named pattern literal")


class Binding(unittest.TestCase):
    def setUp(self):
        self.v = View(Context(FACTS, "subclass"))

    def test_library_expansion_matches_the_single_file(self):
        p = "library.rdfx"
        parts = (
            body(p, "pool", p=X + "q"),
            body(p, "authored"),
            body(p, "tags"),
            body(p, "interests", p=X + "q"),
        )
        expected = observations(self.v, pattern_in(SOURCE))
        for q in [connect(*parts), connect(parts[0], connect(*parts[1:]))]:
            self.assertEqual(q.outputs, ("?r", "?w", "?t"))
            self.assertEqual(observations(self.v, project(q, "?r", "?w")), expected)
        with self.assertRaises(ValueError):
            body(p, "pool", r=X + "q")
        with self.assertRaises(ValueError):
            body(p, "pool", p="?r")

    def test_projection_splits_the_identity_of_a_witness(self):
        g, l = (body("witnesses.rdfx", "onTopic", t=X + topic) for topic in ("graphs", "logic"))
        one = project(connect(g, l), "?r")
        separate = connect(project(g, "?r"), project(l, "?r"))
        pool = body("library.rdfx", "pool", p=X + "q")

        def names(q):
            return {r.removeprefix(X) for (r,), _ in self.v.witnesses(connect(pool, q))}

        self.assertEqual(names(one), {"bo", "cy"})
        self.assertEqual(names(separate), {"bo", "cy", "di", "eli"})
        with self.assertRaises(ValueError):
            project(separate, "?w")

    def test_binding_a_relation_does_not_share_a_hidden_choice_across_uses(self):
        q = pattern_in((EXAMPLES / "compiler/reuse.rdfx").read_text())
        self.assertEqual(q, pattern_in(SOURCE))
        first = Counter(k for k, _ in self.v.witnesses(q))
        twice = Counter(k for k, _ in self.v.witnesses(connect(q, q)))
        self.assertEqual(set(first), set(twice))
        self.assertEqual((first.total(), twice.total()), (9, 13))
        self.assertEqual((first[BO], twice[BO]), (2, 4))
        # A later public variable with the same spelling cannot capture the old local.
        topics = body("library.rdfx", "interests", p=X + "q")
        self.assertEqual(len(connect(q, topics).variables), 4)

    def test_projecting_before_intersection_can_preserve_more_keys(self):
        q = pattern_in((EXAMPLES / "queries/certain.rdfx").read_text())
        cases = [
            View(Context(tuple(t for t in FACTS if t != missing), "subclass"))
            for missing in (GRAPHS, LOGIC)
        ]

        def common(pattern):
            return set.intersection(*({k for k, _ in v.witnesses(pattern)} for v in cases))

        answers = common(project(q, "?r", "?w"))
        reasons = common(q)
        remaining = {row[:2] for row in reasons}
        self.assertEqual((len(answers), len(reasons), len(remaining)), (7, 7, 6))
        self.assertEqual(answers - remaining, {BO})
