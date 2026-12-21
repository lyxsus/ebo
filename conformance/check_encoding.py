"""Exhaust all four-state monoids with a designated identity and all packed codes."""

import unittest
from collections import Counter
from functools import cache
from itertools import combinations_with_replacement, permutations, product

STATES: tuple[int, ...] = (0, 1, 2, 3)
ENCODINGS = tuple(permutations(STATES))
INPUTS = {0, 0xFFFF, 0xAAAA, 0xCCCC, 0xF0F0, 0xFF00}


def tables():
    # Row and column zero are fixed by the identity. Only 27 triples need checking.
    triples = tuple(product((1, 2, 3), repeat=3))
    for entries in product(STATES, repeat=9):
        m = (STATES, (1, *entries[:3]), (2, *entries[3:6]), (3, *entries[6:]))
        if all(m[m[a][b]][c] == m[a][m[b][c]] for a, b, c in triples):
            yield m


def separating(m):
    for observer in range(1, 8):  # complements distinguish the same states
        signatures = {
            tuple((observer >> m[m[a][x]][b]) & 1 for a, b in product(STATES, repeat=2))
            for x in STATES
        }
        if len(signatures) == 4:
            return True
    return False


def encoded(m, code):
    return tuple(
        sum(
            ((code[m[x][y]] >> bit) & 1) << (4 * code[x] + code[y])
            for x, y in product(STATES, repeat=2)
        )
        for bit in range(2)
    )


def independent(bit):
    return {
        sum(
            ((f >> (2 * ((x >> bit) & 1) + ((y >> bit) & 1))) & 1) << (4 * x + y)
            for x, y in product(STATES, repeat=2)
        )
        for f in range(16)
    }


LOCAL = tuple(map(independent, (0, 1)))


@cache
def costs():
    """Minimum binary gates in an expression tree for each 4-input truth table."""
    layers = [INPUTS]
    price = dict.fromkeys(INPUTS, 0)
    while len(price) < 65536:
        n = len(layers)
        reached = set()
        for i in range((n + 1) // 2):
            j = n - 1 - i
            pairs = (
                combinations_with_replacement(layers[i], 2)
                if i == j
                else product(layers[i], layers[j])
            )
            for a, b in pairs:
                reached.update((a & b, a | b, a ^ b))
        reached.difference_update(price)
        if not reached:
            raise AssertionError("stalled below complete truth table coverage")
        price.update(dict.fromkeys(reached, n))
        layers.append(reached)
    return price


def profiles(m):
    price = costs()
    for code in ENCODINGS:
        a, b = encoded(m, code)
        local = int(a in LOCAL[0]) + int(b in LOCAL[1])
        yield price[a] + price[b], local, code


def one_gate(values):
    return {v for a, b in combinations_with_replacement(values, 2) for v in (a & b, a | b, a ^ b)}


class Codes(unittest.TestCase):
    def test_every_table_and_code(self):
        hist, observable = Counter(), Counter()
        cheaper = 0
        for m in tables():
            options = list(profiles(m))
            local = max(k for _, k, _ in options)
            hist[local] += 1
            if separating(m):
                observable[local] += 1
            cheaper += min(options)[0] < options[0][0]
        self.assertEqual(hist, {2: 10, 1: 93, 0: 53})
        self.assertEqual(observable, {2: 10, 1: 93, 0: 48})
        self.assertEqual(cheaper, 125)

    def test_saturating_counter(self):
        m = tuple(tuple(min(3, i + j) for j in STATES) for i in STATES)
        choices = list(profiles(m))
        self.assertEqual(max(k for _, k, _ in choices), 0)
        self.assertEqual(choices[0][0], 9)
        self.assertEqual(min(choices), (8, 0, (0, 1, 3, 2)))

    def test_composing_boolean_functions_with_shared_gates(self):
        # Bit zero is f(0), bit one is f(1). Compose f then g.
        def compose(f, g):
            return sum(((g >> ((f >> i) & 1)) & 1) << i for i in range(2))

        m = tuple(tuple(compose(f, g) for g in STATES) for f in STATES)
        affine = tuple((f & 1) | (((f & 1) ^ (f >> 1)) << 1) for f in STATES)
        prices: dict[tuple[int, ...], int] = {code: cost for cost, _, code in profiles(m)}
        self.assertEqual((prices[STATES], prices[affine], min(prices.values())), (6, 3, 3))
        for f, g in product(STATES, repeat=2):
            a, b = affine[f] >> 1, affine[f] & 1
            c, d = affine[g] >> 1, affine[g] & 1
            self.assertEqual(affine[compose(f, g)], ((a & c) << 1) | (d ^ (b & c)))
        # A tree bound alone does not exclude a circuit sharing a gate.
        possible = set()
        for t in one_gate(INPUTS):
            base = INPUTS | {t}
            possible.update(tuple(sorted((a, b))) for a, b in product(base, one_gate(base)))
        self.assertTrue(all(tuple(sorted(encoded(m, code))) not in possible for code in ENCODINGS))
