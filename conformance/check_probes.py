"""A probe can carry enough information while a bounded grammar misses its use."""

import unittest
from fractions import Fraction
from itertools import chain, combinations_with_replacement, product

from conformance.check_composition import pool
from conformance.composition import OPS, expressions


def merges(values, n):
    # First n samples are singletons. The rest are ordered pairs in product order.
    ops = OPS | {"min": min, "max": max, "left": lambda a, b: a, "right": lambda a, b: b}
    if set(values) <= {0, 1}:
        ops["xor"] = lambda a, b: int(a != b)
    for symbol, op in ops.items():
        if symbol == "/" and 0 in values[:n]:
            continue
        if all(
            op(values[i], values[j]) == values[n + i * n + j]
            for i, j in product(range(n), repeat=2)
        ):
            yield symbol


def find(left, right, extra=False):
    letters = tuple(product((0, 1), (-1, 0, 1)))
    samples = tuple((x,) for x in letters) + tuple(product(letters, repeat=2))
    seeds = {
        k: tuple(pool(xs + probe) for xs in samples)
        for k, probe in [("m", ()), ("p", (left,)), ("q", (right,))]
    }
    for literal in range(3 if extra else 2):
        seeds[str(literal)] = (Fraction(literal),) * len(samples)
    levels = expressions(seeds, 3)
    compatible = [
        (name, values, laws)
        for name, values in chain.from_iterable(levels)
        if (laws := tuple(merges(values, len(letters))))
    ]
    fits = []
    for (a, x, first), (b, y, second) in product(compatible, repeat=2):
        for op, f in OPS.items():
            if op == "/" and 0 in y:
                continue
            if all(f(i, j) == m for i, j, m in zip(x, y, seeds["m"], strict=True)):
                fits.append((a, first, op, b, second))
    return tuple(map(len, levels)), fits


class Probes(unittest.TestCase):
    def test_a_search_limit_is_distinct_from_an_information_limit(self):
        letters = tuple(product((0, 1), (-1, 0, 1)))
        found = []
        for a, b in combinations_with_replacement(letters, 2):
            sizes, fits = find(a, b)
            if (a, b) == ((0, 0), (0, 1)):
                self.assertEqual(sizes, (5, 32, 230, 2157))
                self.assertTrue(fits)
                for _, f, op, _, g in fits:
                    self.assertEqual((f, op, g), (("+",), "/", ("+",)))
            if fits:
                found.append((a, b))
        self.assertEqual(len(found), 4)
        self.assertTrue(all(a[0] == b[0] and a[1] != b[1] for a, b in found))
        for t in (0, 1):
            pair = ((t, -1), (t, 1))
            self.assertNotIn(pair, found)
            self.assertTrue(find(*pair, extra=True)[1])

    def test_controls_identify_distinct_operations(self):
        for inputs, operation, label in [
            ((1, 2, 3), max, "max"),
            ((1, 2, 3), lambda x, y: x * y, "*"),
            ((1, 2, 3), lambda x, y: y, "right"),
            ((0, 1), lambda x, y: x ^ y, "xor"),
        ]:
            samples = (*inputs, *(operation(x, y) for x, y in product(inputs, repeat=2)))
            self.assertEqual(tuple(merges(samples, len(inputs))), (label,))
