"""Compare symbolic closure with explicit worlds and with graph recomputation."""

import unittest
from collections import Counter
from functools import reduce
from itertools import chain, combinations, product
from operator import or_

from conformance.affine import Span
from conformance.check_review import BO, FACTS, FELLOW, SOURCE, X
from conformance.lineage import (
    both,
    complement_variables,
    dimensions,
    downset_size,
    evaluate,
    lineage,
    projected,
    subsets,
)
from conformance.model import SUB, TYPE, Context, Query, View, pattern_in


def interpolate(table):
    """Exhaustive reference on a tiny domain. Isolate each monomial by subtraction."""
    terms = {}
    for world, value in enumerate(table):
        c = value - evaluate(terms, world)
        if c:
            terms[world] = c
    return terms


def explicit_dimensions(table):
    # Independent enumeration of all distinct last writes to three bits.
    for key, ops in (("remove", (None, 0)), ("add", (None, 1)), ("mutable", (None, 0, 1))):
        span = Span()
        span.add((1,) * len(table))
        for edits in product(ops, repeat=3):
            add = sum(1 << i for i, x in enumerate(edits) if x == 1)
            remove = sum(1 << i for i, x in enumerate(edits) if x == 0)
            span.add(tuple(table[(s & ~remove) | add] for s in range(len(table))))
        yield key, len(span.rows) - 1


def compare(test, facts, query, worlds):
    all_witnesses = lineage(View(Context(facts, "subclass")), query)
    keys = projected(all_witnesses)
    for mask in worlds:
        rows = tuple(t for i, t in enumerate(facts) if mask >> i & 1)
        actual = Counter(k for k, _ in View(Context(rows, "subclass")).witnesses(query))
        test.assertEqual(set(actual), {k for k, f in keys.items() if evaluate(f, mask)})
        test.assertEqual(
            actual,
            Counter(
                {
                    k: sum(evaluate(f, mask) for f in witnesses)
                    for k, witnesses in all_witnesses.items()
                }
            ),
        )
    return all_witnesses, keys


class Lineage(unittest.TestCase):
    def test_every_boolean_observation_on_three_facts(self):
        for table in product((0, 1), repeat=8):
            formula = interpolate(table)
            self.assertEqual(dimensions((formula,)), dict(explicit_dimensions(table)))
            absent = complement_variables(formula)
            self.assertEqual(tuple(evaluate(absent, 7 ^ m) for m in range(8)), table)

    def test_alternative_type_paths_duplicate_source_and_cycle(self):
        person = X + "bo"
        fellow = person, TYPE, FELLOW[0]
        facts = (
            fellow,
            fellow,
            FELLOW,
            (FELLOW[2], SUB, FELLOW[0]),
            (person, TYPE, FELLOW[2]),
            (FELLOW[0], SUB, "c"),
            ("c", SUB, FELLOW[2]),
        )
        q = Query(("?x",), (("?x", TYPE, FELLOW[2]),))
        _, keys = compare(self, facts, q, range(1 << len(facts)))
        relevant = reduce(or_, keys[(person,)])
        # The back edge can never create the first grounded proof.
        self.assertEqual(relevant, 0b1110111)

    def test_review_without_a_world_table(self):
        q = pattern_in(SOURCE)
        n = len(FACTS)
        self.assertEqual(n, 33)
        full = (1 << n) - 1
        edits = [full - sum(1 << i for i in c) for k in range(4) for c in combinations(range(n), k)]
        self.assertEqual(len(edits), 6018)
        witnesses, keys = compare(self, FACTS, q, edits)
        self.assertEqual(
            dimensions(tuple(witnesses[BO])), {"remove": 2, "add": 111, "mutable": 111}
        )
        self.assertEqual(dimensions((keys[BO],)), {"remove": 3, "add": 159, "mutable": 255})
        all_witnesses = tuple(chain.from_iterable(witnesses.values()))
        all_rows = tuple(keys.values())
        self.assertEqual(dimensions(all_witnesses), {"remove": 9, "add": 326, "mutable": 326})
        self.assertEqual(dimensions(all_rows), {"remove": 11, "add": 408, "mutable": 541})
        # Directly enumerate small downsets, independent of the recursive counter.
        self.assertEqual(len({s for f in all_rows for m in f for s in subsets(m)}), 542)
        relevant = reduce(or_, chain.from_iterable(all_rows))
        self.assertEqual(relevant.bit_count(), 27)
        joint = reduce(both, all_rows, {0: 1})
        self.assertIn(relevant, joint)
        self.assertEqual(downset_size(joint) - 1, 134_217_727)
        with self.assertRaises(OverflowError):
            complement_variables(joint)
