"""Search for a change of observable, then simplify the induced merge algebra."""

import unittest
from fractions import Fraction
from itertools import combinations_with_replacement, product

from conformance.affine import Span, apply
from conformance.composition import Algebra, anchors, fit, transpose


def variance(xs):
    n = len(xs)
    return Fraction(n * sum(v * v for v in xs) - sum(xs) ** 2, n**2)


def lifting(sample, power):
    span = Span()
    span.add((1,) * len(sample))
    span.add(tuple(map(len, sample)))
    selected = []
    for y in ((), *sample):
        if span.add(tuple(len(x + y) ** power * variance(x + y) for x in sample)):
            selected.append(y)
    return len(span.rows), tuple(selected)


def additive_directions(algebra):
    # The first coordinate is the homogeneous 1. Select small linear
    # combinations whose merge is exactly addition, including its linear terms.
    d = len(algebra.forms)

    def additive(c):
        for i, j in product(range(d), repeat=2):
            observed = sum(x * form[i][j] for x, form in zip(c, algebra.forms, strict=True))
            if observed != (c[j] if i == 0 else 0) + (c[i] if j == 0 else 0):
                return False
        return True

    def order(c):
        nz = [i for i, x in enumerate(c) if x]
        return len(nz), nz[-1] - nz[0], nz[0]

    candidates = [
        (0, *coeffs)
        for coeffs in product((-1, 0, 1), repeat=d - 1)
        if next((x for x in reversed(coeffs) if x), 0) == 1
    ]
    s = Span()
    for c in sorted(candidates, key=order):
        if additive(c):
            s.add(c)
    return tuple(s.rows)


def quadratic(values):
    return (1, *values, *(a * b for a, b in combinations_with_replacement(values, 2)))


class Variance(unittest.TestCase):
    def test_identify_a_small_closed_space_and_an_additive_encoding(self):
        sample = tuple(xs for n in (1, 2, 3) for xs in product((0, 1, -1), repeat=n))
        choices = [lifting(sample, k) for k in range(4)]
        self.assertEqual([r for r, _ in choices], [10, 10, 5, 8])
        d = min(range(len(choices)), key=lambda k: choices[k][0])
        _, suffixes = choices[d]
        self.assertEqual(suffixes, ((), (0,), (1,)))

        def state(xs):
            return (1, len(xs), *(len(xs + y) ** d * variance(xs + y) for y in suffixes))

        values = tuple(map(state, sample))
        indices, inverse = anchors(values)
        pairs = tuple(state(x + y) for x, y in product(sample, repeat=2))
        forms = tuple(
            fit(row, len(sample), indices, inverse) for row in transpose((*values, *pairs))
        )
        algebra = Algebra(("n", "D", "D0", "D1"), forms)
        self.assertTrue(algebra.associative())
        for (a, b), want in zip(product(values, repeat=2), pairs, strict=True):
            self.assertEqual(algebra.merge(a, b), want)

        code = additive_directions(algebra)
        self.assertEqual(code, ((0, 1, 0, 0, 0), (0, 0, -1, 1, 0), (0, 0, 0, -1, 1)))

        def encode(xs):
            return apply(code, state(xs))

        basis = tuple(quadratic(encode(xs)) for xs in sample)
        points, inv = anchors(basis)
        decoder = apply(inv, tuple(values[i][2] for i in points))
        self.assertEqual(
            decoder, (0, 0, 0, 0, Fraction(-1, 4), 1, Fraction(1, 2), 0, 0, Fraction(-1, 4))
        )
        for row, v in zip(basis, values, strict=True):
            self.assertEqual(apply((decoder,), row)[0], v[2])

        count = 0
        for xs in product((-3, -1, 0, 1, 2), repeat=5):
            expected = state(xs)
            wanted = encode(xs)
            self.assertEqual(wanted, (len(xs), sum(x * x for x in xs), len(xs) - 2 * sum(xs)))
            for i in range(1, 5):
                a, b = xs[:i], xs[i:]
                self.assertEqual(algebra.merge(state(a), state(b)), expected)
                joined = tuple(x + y for x, y in zip(encode(a), encode(b), strict=True))
                self.assertEqual(joined, wanted)
                self.assertEqual(
                    apply((decoder,), quadratic(joined))[0] / len(xs) ** d, variance(xs)
                )
                count += 1
        self.assertEqual(count, 12500)

    def test_direct_observation_rank_keeps_growing(self):
        s = Span()
        for i in range(1, 11):
            s.add(tuple(variance((0,) * i + (1,) * j) for j in range(1, 11)))
        self.assertEqual(len(s.rows), 10)
