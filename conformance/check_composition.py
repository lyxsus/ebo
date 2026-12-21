"""Distinguishing continuations, additive coordinates and joint merge synthesis."""

import unittest
from collections import Counter
from fractions import Fraction
from itertools import chain, combinations_with_replacement, product

from conformance.affine import Span
from conformance.composition import closure, decoders, expressions, programs, run


def pool(tokens, weight=lambda t: 2**t):
    return Fraction(sum(weight(t) * v for t, v in tokens), sum(weight(t) for t, _ in tokens))


def recurrence(tokens):
    x = 0
    for t, v in tokens:
        x = 2**t * x + v
    return Fraction(x)


def classes(letters, words, oracle):
    return [(oracle(xs), *(oracle(xs + (letter,)) for letter in letters)) for xs in words]


def additive(letters, words, behavior):
    # All we see here are anonymized letter counts and the partition.
    groups = {}
    span = Span()
    for xs, signature in zip(words, behavior, strict=True):
        counts = Counter(xs)
        row = tuple(counts[k] for k in letters)
        first = groups.setdefault(signature, row)
        if row != first:
            span.add(tuple(a - b for a, b in zip(row, first, strict=True)))
    # Anchor the arbitrary scale at the first unit entry on the zero/one pair.
    return tuple(
        tuple(Fraction(c, vector[j]) for c in vector)
        for j, vector in enumerate(span.null_basis(), start=1)
    )


def search(letters, oracle):
    n = len(letters)
    words = tuple((x,) for x in letters) + tuple(product(letters, repeat=2))
    obs = {
        name: tuple(oracle(prefix + xs) for xs in words)
        for name, prefix in [("m", ()), ("p", ((0, 0),)), ("q", ((0, 1),))]
    }
    obs.update({"0": (0,) * len(words), "1": (1,) * len(words)})
    columns = list(chain.from_iterable(expressions(obs, 2)))
    found = {}
    counts = Counter(features=len(columns))
    for surviving, algebra, states in closure(columns, n):
        counts["surviving"] = surviving
        counts["closed"] += 1
        decoder = next(decoders(tuple((*s, Fraction(0)) for s in states), obs["m"], 2), None)
        if decoder is not None:
            found[algebra.names] = algebra, decoder
    counts["decoded"] = len(found)
    return counts, found


class Composition(unittest.TestCase):
    def test_reading_a_suffix_and_combining_chunks_have_different_contexts(self):
        # Three states for recognizing words that end in ab.
        identity = (0, 1, 2)
        letters = ((1, 1, 1), (0, 2, 0))

        def then(f, g):
            return tuple(g[i] for i in f)

        elements: list[tuple[int, ...]] = [identity]
        for x in elements:
            for y in letters:
                z = then(x, y)
                if z not in elements:
                    elements.append(z)

        def partition(left, right):
            return {
                tuple(then(then(a, x), b)[0] == 2 for a, b in product(left, right))
                for x in elements
            }

        self.assertEqual(len(elements), 5)
        self.assertEqual(len(partition([identity], [identity])), 2)
        self.assertEqual(len(partition([identity], elements)), 3)
        self.assertEqual(len(partition(elements, elements)), 5)

    def test_disjointness_is_a_real_optimization_precondition(self):
        worlds = range(64)

        def ok(w):
            return w.bit_count() <= 2

        def size(w):
            return min(3, w.bit_count())

        union = {tuple(ok(x | y) for y in worlds) for x in worlds}
        updates = [
            (
                sum(1 << i for i, t in enumerate(word) if t == 1),
                sum(1 << i for i, t in enumerate(word) if t == 2),
            )
            for word in product(range(3), repeat=6)
        ]
        mutable = {tuple(ok((x | add) & ~remove) for add, remove in updates) for x in worlds}
        self.assertEqual((len(set(map(size, worlds))), len(union), len(mutable)), (4, 23, 64))
        errors = [
            (x, y) for x, y in product(worlds, repeat=2) if (size(x) + size(y) <= 2) != ok(x | y)
        ]
        self.assertEqual(len(errors), 75)
        self.assertTrue(all(x & y for x, y in errors))

    def test_recover_additive_features_from_anonymous_letters(self):
        letters = tuple(product(range(4), (-1, 0, 1)))
        bags = [s for n in (1, 2, 3) for s in combinations_with_replacement(letters, n)]
        self.assertEqual(len(bags), 454)
        self.assertEqual([len(programs(2, k)) for k in range(3)], [2, 16, 256])
        for weights in [(1, 2, 4, 8), (1, 1, 1, 1), (1, 2, 5, 10)]:

            def oracle(xs, w=weights):
                return pool(xs, w.__getitem__)

            behavior = classes(letters, bags, oracle)
            if weights == (1, 2, 4, 8):
                self.assertEqual(len({r[0] for r in behavior}), 101)
                self.assertEqual(
                    {len({(r[0], r[j]) for r in behavior}) for j in range(1, 13)}, {213}
                )
                self.assertEqual(len(set(behavior)), 231)
                adaptive = [(r[0], r[1] if r[0] != -1 else r[2]) for r in behavior]
                self.assertEqual(len(set(adaptive)), 231)
            a, b = additive(letters, bags, behavior)
            self.assertEqual(a, tuple(weights[t] * (1 - v) for t, v in letters))
            self.assertEqual(b, tuple(weights[t] * v for t, v in letters))
            lookup = dict(zip(letters, zip(a, b, strict=True), strict=True))

            def encode(xs, coordinates=lookup):
                return tuple(map(sum, zip(*(coordinates[x] for x in xs), strict=True)))

            fits = list(decoders([encode(s) for s in bags], [r[0] for r in behavior], 2))
            self.assertEqual(set(fits), {("/", 1, ("+", 0, 1)), ("/", 1, ("+", 1, 0))})
            held = 0
            for n in (4, 5):
                for xs in combinations_with_replacement(letters, n):
                    self.assertEqual(run(fits[0], encode(xs)), oracle(xs))
                    held += 1
            self.assertEqual(held, 5733)

    def test_joint_search_for_an_unordered_and_an_ordered_task(self):
        letters = tuple(product(range(3), (-1, 0, 1)))
        held = tuple(product(range(4), range(-2, 3)))
        for oracle, sizes, names in [
            (pool, (267, 19, 26, 3), ("(p/(q-p))", "(1/(q-p))")),
            (recurrence, (108, 62, 937, 472), ("m", "(q-m)")),
        ]:
            counts, solutions = search(letters, oracle)
            self.assertEqual(
                tuple(counts[k] for k in ("features", "surviving", "closed", "decoded")), sizes
            )
            # Pick one readable representative only after enumerating all solutions.
            algebra, decoder = solutions[names]
            self.assertTrue(algebra.associative())
            if oracle is pool:
                self.assertTrue(all(tuple(zip(*m, strict=True)) == m for m in algebra.forms))
            else:
                self.assertTrue(any(tuple(zip(*m, strict=True)) != m for m in algebra.forms))

            def state(xs, f=oracle):
                m = f(xs)
                p = f(((0, 0), *xs))
                q = f(((0, 1), *xs))
                if f is pool:
                    return (1, p / (q - p), 1 / (q - p))
                return (1, m, q - m)

            singles = {x: state((x,)) for x in held}
            pairs = {}
            for x, y in product(held, repeat=2):
                pairs[x, y] = algebra.merge(singles[x], singles[y])
                self.assertEqual(pairs[x, y], state((x, y)))
            checked = 0
            for x, y, z in product(held, repeat=3):
                expected = state((x, y, z))
                for predicted in (
                    algebra.merge(pairs[x, y], singles[z]),
                    algebra.merge(singles[x], pairs[y, z]),
                ):
                    self.assertEqual(predicted, expected)
                    self.assertEqual(run(decoder, (*predicted, Fraction(0))), oracle((x, y, z)))
                    checked += 1
            self.assertEqual(checked, 16000)
