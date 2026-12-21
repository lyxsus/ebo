"""Search for the least expected number of fact reads on a tiny decision problem."""

import unittest
from fractions import Fraction
from functools import cache, reduce
from operator import or_

from conformance.check_review import BO, FACTS, GRAPHS, LOGIC, SOURCE
from conformance.lineage import both, either, evaluate, lineage, restrict, subsets
from conformance.model import Context, View, pattern_in


def decide(knowledge, goal):
    """Inputs are Boolean indicators on a declared finite universe."""
    if not knowledge:
        raise ValueError("inconsistent premises")
    yes = both(knowledge, goal)
    if not yes:
        return False
    return True if yes == knowledge else None


def plan(knowledge, goal, allowed):
    """Each available bit costs one read. Uniform prior conditioned on knowledge.

    Return (expected cost, tree). Leaves are booleans, None denotes no legal
    plan. This is offline search. No actual permissions are granted or used.
    """

    def freeze(p):
        return tuple(sorted(p.items()))

    def mass(p):
        return sum(Fraction(c, 1 << m.bit_count()) for m, c in p.items())

    @cache
    def visit(k, g, available):
        known, wanted = dict(k), dict(g)
        truth = decide(known, wanted)
        if truth is not None:
            return Fraction(0), truth
        best = None
        choices = available
        while choices:
            bit = choices & -choices
            choices ^= bit
            children = []
            cost = Fraction(1)
            for present in (False, True):
                branch = restrict(known, bit, present)
                if not branch:
                    break  # reading a predetermined bit is always redundant
                outcome = visit(
                    freeze(branch), freeze(restrict(wanted, bit, present)), available ^ bit
                )
                if outcome is None:
                    break
                price, child = outcome
                children.append(child)
                cost += mass(branch) * price / (2 * mass(known))
            if len(children) == 2 and (best is None or cost < best[0]):
                best = cost, (bit, *children)
        return best

    return visit(freeze(knowledge), freeze(goal), allowed)


def replay(tree, world, allowed):
    count = 0
    while not isinstance(tree, bool):
        bit, no, yes = tree
        if bit.bit_count() != 1 or not bit & allowed:
            raise ValueError("unavailable read")
        tree = yes if world & bit else no
        allowed ^= bit
        count += 1
    return count, tree


def bo_topics():
    answers = lineage(View(Context(FACTS, "subclass")), pattern_in(SOURCE))
    return answers[BO]


class Knowledge(unittest.TestCase):
    def test_certain_row_unknown_witness(self):
        a = 1 << FACTS.index(GRAPHS)
        b = 1 << FACTS.index(LOGIC)
        alternatives = bo_topics()
        relevant = reduce(or_, (m for p in alternatives for m in p))
        # Every shared premise holds. Only which topic survives is open.
        fixed = relevant ^ a ^ b

        def simplify(p):
            while any(m & fixed for m in p):
                pending = reduce(or_, p) & fixed
                p = restrict(p, pending & -pending, True)
            return p

        ga, gb = map(simplify, alternatives)
        self.assertEqual({frozenset(ga), frozenset(gb)}, {frozenset({a}), frozenset({b})})
        row = either(ga, gb)
        exclusive = {a: 1, b: 1, a | b: -2}
        equal = {0: 1, a: -1, b: -1, a | b: 2}
        self.assertEqual(plan(exclusive, row, 0), (0, True))
        self.assertIsNone(plan(equal, row, 0))
        self.assertIsNone(plan(exclusive, ga, 0))
        self.assertIsNone(plan(exclusive, gb, 0))
        # Even reading the other bit suffices under this correlation.
        for allowed in (a, b):
            result = plan(exclusive, ga, allowed)
            assert result is not None
            price, tree = result
            self.assertEqual(price, 1)
            for world in (a, b):
                self.assertEqual(replay(tree, world, allowed), (1, bool(evaluate(ga, world))))
            with self.assertRaises(ValueError):
                replay(tree, a, 0)
        with self.assertRaises(ValueError):
            decide(both(exclusive, equal), row)

    def test_smallest_expected_read_cost_for_membership(self):
        row = either(*bo_topics())
        relevant = reduce(or_, row)
        self.assertEqual(relevant.bit_count(), 8)
        result = plan({0: 1}, row, relevant)
        assert result is not None
        cost, tree = result
        self.assertEqual(cost, Fraction(261, 128))
        observed = []
        for world in subsets(relevant):
            visits, answer = replay(tree, world, relevant)
            self.assertEqual(answer, bool(evaluate(row, world)))
            observed.append(visits)
        self.assertEqual((max(observed), Fraction(sum(observed), len(observed))), (8, cost))
        # Every bit has a pair of worlds differing in that bit alone.
        for i in range(relevant.bit_length()):
            bit = 1 << i
            if relevant & bit:
                self.assertTrue(
                    any(evaluate(row, w) != evaluate(row, w | bit) for w in subsets(relevant ^ bit))
                )
