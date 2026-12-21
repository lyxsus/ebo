"""Syntax tests and a separate finite reference for name propagation."""

import unittest
from collections import Counter
from itertools import product

from grammar import parse


def propagate(edges, local):
    """Synchronous set propagation over the three modules."""
    known = [{x} - {None} for x in local]
    for _ in range(3):
        propagated = [s.copy() for s in known]
        for a, b in edges:
            propagated[a].update(known[b])
        if known == propagated:
            break
        known = propagated
    else:
        raise AssertionError("Propagation did not stabilize")
    return known


class NamespaceTests(unittest.TestCase):
    def test_layout_and_triple_boundaries(self):
        compact = "::=<urn:r:>. org::=<urn:o:>. ::bo:org::Researcher{employer org::lab}."
        spaced = (
            ":: = <urn:r:> . org :: = <urn:o:> . ::bo : org::Researcher { employer org::lab } ."
        )
        for mode in ("dataset", "program"):
            tree = parse(compact, mode)
            self.assertEqual(tree, parse(spaced, mode))
            self.assertEqual(tree, parse(spaced.replace(" ", "\n"), mode))
        triple = parse("a ::b ::c.", "dataset")
        self.assertEqual(
            [str(ref.children[0]) for ref in triple.find_data("ref")], ["::b", "::c", "a"]
        )
        self.assertEqual(parse("a::b::c.", "program").children[0].data, "ref")
        self.assertEqual(parse("::bo: ::Person.", "dataset").children[0].data, "fact")

    def test_iri_values_imports_and_lookup(self):
        tree = parse(
            'src = <urn:repo>. org = vocabulary(src). people = import("./people.rdfx").'
            "v = org::(key). f(math, x) = math::norm(x). result = ::."
        )
        for node in ("import_value", "lookup", "default_namespace"):
            self.assertEqual(len(list(tree.find_data(node))), 1)
        self.assertEqual(parse("ns::(name)", "expression"), parse("ns :: ( name )", "expression"))
        parse("std::math::linear::inverse(A)", "expression")
        parse("v:: = <urn:v:>. v::bo v::p v::graph.", "dataset")
        parse("square(x) = x*x.")

    def test_data_boundary_and_invalid_bindings(self):
        for source in (
            'a = import("./x").',
            "ns = vocabulary(<urn:test:>).",
            "::.",
            "a::(key).",
            "bo: ns::(key).",
            "a::b::c.",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source, "dataset")
        for source in (
            ':: = import("x").',
            'org:: = "url".',
            "a::b:: = <urn:x>.",
            "a:: = <urn:a>. a = 3.",
            ":: = <urn:a>. :: = <urn:b>.",
            'namespace a "urn:x". a:: = <urn:y>.',
            "org::lab = x.",
            "f(ns::key) = key.",
            "ns::().",
            "a:::b.",
        ):
            with self.subTest(source=source), self.assertRaises(SyntaxError):
                parse(source)

    def test_legacy_spellings_remain_readable(self):
        parse('namespace "urn:x". namespace p "urn:p:". p::a: T.', "dataset")
        parse('import {A, B} from "./x". import "./y" as people.')
        with self.assertRaises(SyntaxError):
            parse('import "./x" as p. p:: = <urn:p:>.')

    def test_positive_reexports_finite_reference(self):
        # One exported name, three modules. Each can supply no term, X or Y.
        # Compare synchronous propagation with independent reachability.
        modules = range(3)
        links = [(i, j) for i in modules for j in modules if i != j]
        counts, cyclic = Counter(), Counter()
        for mask in range(64):
            edges = [pair for k, pair in enumerate(links) if mask & (1 << k)]
            closures = []
            for root in modules:
                reached, todo = {root}, [root]
                while todo:
                    src = todo.pop()
                    for a, b in edges:
                        if a == src and b not in reached:
                            reached.add(b)
                            todo.append(b)
                closures.append(reached)
            for local in product((None, "X", "Y"), repeat=3):
                known = propagate(edges, local)
                self.assertEqual(known, [{local[j] for j in reach} - {None} for reach in closures])
                counts[len(known[0])] += 1
                if all(len(c) == 3 for c in closures):
                    cyclic[len(known[0])] += 1
        self.assertEqual(counts, {0: 224, 1: 1024, 2: 480})
        self.assertEqual(cyclic, {0: 18, 1: 252, 2: 216})
