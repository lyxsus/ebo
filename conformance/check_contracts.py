"""Bounded laws for processes, observations, authority and allowed answers."""

import unittest
from functools import reduce
from itertools import combinations, product
from operator import and_

# Two ordinary outcomes and a distinguished failure. The unit of execution is
# a whole result, so an empty relation can itself be a successful outcome.
FAIL = 2
OUTCOMES = tuple(frozenset(j for j in range(3) if i >> j & 1) for i in range(8))
STEPS = tuple(product(OUTCOMES, repeat=2))


def wp(step, allowed):
    """All outcomes must be allowed. A possible failure blocks a guarantee."""
    return frozenset(
        x
        for x, outcomes in enumerate(step)
        if outcomes and FAIL not in outcomes and outcomes <= allowed
    )


def sequence(first, second):
    def resume(y):
        # A stuck branch cannot disappear just because its sibling succeeded.
        return (FAIL,) if y == FAIL or not second[y] else second[y]

    return tuple(frozenset(z for y in ys for z in resume(y)) for ys in first)


def partitions(n, prefix=(0,)):
    """Restricted growth strings name each unlabeled partition once."""
    if len(prefix) == n:
        yield prefix
        return
    for block in range(max(prefix) + 2):
        yield from partitions(n, (*prefix, block))


def can_decode(messages, acceptable):
    """Bit j means action j is permitted. Same message implies a single decoder choice."""
    groups = {}
    for message, actions in zip(messages, acceptable, strict=True):
        groups[message] = groups.get(message, actions) & actions
    return all(groups.values())


def coarser(a, b):
    return all(b[i] != b[j] or a[i] == a[j] for i, j in combinations(range(len(a)), 2))


class Contracts(unittest.TestCase):
    def test_pullback_of_a_requirement(self):
        # Include the postcondition false and all failure paths.
        for first, second in product(STEPS, repeat=2):
            combined = sequence(first, second)
            for allowed in (set(), {0}, {1}, {0, 1}):
                self.assertEqual(wp(combined, allowed), wp(first, wp(second, allowed)))
        self.assertEqual(len(STEPS) ** 2 * 4, 16384)
        self.assertEqual(wp(({0, FAIL}, {1}), {0, 1}), {1})
        self.assertEqual(wp(({0, FAIL}, {1}), {0, 1, FAIL}), {1})
        self.assertEqual(wp(sequence(({0, 1},), ({0}, set())), {0}), set())
        self.assertEqual(wp((set(),), {0, 1}), set())
        self.assertEqual(wp(({frozenset()},), {frozenset()}), {0})

    def test_fanout_retains_a_single_choice(self):
        # Pull equality through copying a result and through two evaluations.
        eq = {(0, 0), (1, 1)}
        copy = ({(0, 0)}, {(1, 1)})
        disagreements = 0
        for step in STEPS:
            shared = sequence(step, copy)
            independent = tuple(set(product(ys, repeat=2)) for ys in step)
            self.assertEqual(wp(shared, eq), wp(step, {0, 1}))
            self.assertEqual(
                wp(shared, eq) - wp(independent, eq),
                {i for i, ys in enumerate(step) if ys == {0, 1}},
            )
            disagreements += wp(shared, eq) != wp(independent, eq)
        self.assertEqual(disagreements, 15)

    def test_compatible_pairs_can_be_impossible_together(self):
        # Three possible worlds and three possible actions. Every pair has
        # a common choice, yet no single choice works for all three worlds.
        triangle = (0b011, 0b110, 0b101)
        self.assertTrue(all(a & b for a, b in combinations(triangle, 2)))
        self.assertFalse(can_decode((0, 0, 0), triangle))
        self.assertTrue(can_decode((0, 0, 1), triangle))
        # Values 0,1,2 with outputs in {0,2} and absolute tolerance 1.
        tolerance = (0b01, 0b11, 0b10)
        self.assertTrue(can_decode((0, 0, 1), tolerance))
        self.assertTrue(can_decode((0, 1, 1), tolerance))
        self.assertFalse(can_decode((0, 0, 0), tolerance))

    def test_all_three_world_contracts(self):
        no_coarsest = pairwise_trap = 0
        for table in product(range(1, 8), repeat=3):
            valid = [p for p in partitions(3) if can_decode(p, table)]
            # Independent oracle: enumerate complete decoders for each partition.
            for p in partitions(3):
                decodable = any(
                    all(table[i] & (1 << d[p[i]]) for i in range(3))
                    for d in product(range(3), repeat=len(set(p)))
                )
                self.assertEqual(decodable, p in valid)
            # Fewest messages = size of a smallest set hitting every allowed set.
            hitting = min(m.bit_count() for m in range(1, 8) if all(m & a for a in table))
            self.assertEqual(hitting, min(len(set(p)) for p in valid))
            if not any(all(coarser(p, q) for q in valid) for p in valid):
                no_coarsest += 1
            if all(a & b for a, b in combinations(table, 2)) and not reduce(and_, table):
                pairwise_trap += 1
        self.assertEqual((no_coarsest, pairwise_trap), (96, 6))
