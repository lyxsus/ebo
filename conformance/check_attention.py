"""Recover a mergeable summary from examples, then check it against the math.

Use score t in log-base-2 units so integer t gives an exact rational weight.
The proposer knows additive features and a rational decoder family. Only the
oracle and the independent certificate checker know the target operation.
"""

import unittest
from collections import Counter
from fractions import Fraction
from itertools import combinations, combinations_with_replacement, product
from math import exp, log
from struct import pack, unpack

from conformance.affine import Span


def attention(tokens):
    weights = [Fraction(2) ** t for t, _ in tokens]
    return sum(v * (w / sum(weights)) for w, (_, v) in zip(weights, tokens, strict=True))


def features(degree, exponential):
    # Monomials of t, v and optionally 2^t, including the constant feature.
    return tuple(
        (i, j, k)
        for i, j, k in product(range(degree + 1), repeat=3)
        if i + j + k <= degree and (exponential or not k)
    )


def moment(key, tokens):
    i, j, k = key
    return sum(t**i * v**j * Fraction(2) ** (k * t) for t, v in tokens)


def propose(examples, keys):
    # Look for two unknown linear forms P, Q with P(X) - output(X) Q(X) = 0.
    equations = Span()
    for bag, answer in examples:
        row = tuple(moment(key, bag) for key in keys)
        equations.add((*row, *(-answer * x for x in row)))
    nullity = 2 * len(keys) - len(equations.rows)
    if nullity != 1:
        return nullity, None
    coefficients = equations.unique_null_direction()
    return nullity, tuple(
        {key: c for key, c in zip(keys, part, strict=True) if c}
        for part in (coefficients[: len(keys)], coefficients[len(keys) :])
    )


def verifies(p, q):
    """A sufficient certificate for all nonempty finite pools in exact arithmetic.

    Treat weight w as an independent positive variable. Expand the symmetric
    two-token polynomial P(X) W(X) - Q(X) V(X), where V sums w*v. Checking
    both cross terms also covers equal tokens. Sum over all unordered pairs
    and the diagonal to prove the identity for every pool.
    """
    # The decoder divides by a strictly positive number. The test is conservative.
    if any(c < 0 or i % 2 or j % 2 for (i, j, _), c in q.items()):
        return False
    if not any(c > 0 and i == j == 0 for (i, j, _), c in q.items()):
        return False
    terms = Counter()
    for form, other, sign in [(p, (0, 0, 1), 1), (q, (0, 1, 1), -1)]:
        for a, coefficient in form.items():
            if len(a) != 3 or any(type(k) is not int or k < 0 for k in a):
                return False
            if type(coefficient) not in (int, Fraction):
                return False
            terms[a, other] += sign * coefficient
            terms[other, a] += sign * coefficient
    return not any(terms.values())


def encode(forms, tokens):
    return tuple(sum(c * moment(key, tokens) for key, c in form.items()) for form in forms)


class Attention(unittest.TestCase):
    def test_propose_then_prove(self):
        alphabet = tuple(product(range(-3, 4), (-2, 0, 3)))
        samples = [(x,) for x in alphabet] + list(combinations(alphabet, 2))
        examples = [(xs, attention(xs)) for xs in samples]
        self.assertEqual(len(examples), 231)
        for degree, exponential in [(0, False), (1, False), (1, True), (2, False)]:
            self.assertEqual(propose(examples, features(degree, exponential)), (0, None))
        nullity, forms = propose(examples, features(2, True))
        self.assertEqual(nullity, 1)
        assert forms is not None
        self.assertTrue(verifies(*forms))
        p, q = forms
        self.assertEqual((p, q), ({(0, 1, 1): 1}, {(0, 0, 1): 1}))
        self.assertFalse(verifies(p, {(0, 0, 0): 1}))
        self.assertFalse(verifies({}, {}))
        self.assertFalse(verifies(p | {(0, 0, 0): 1}, q))
        # Another alphabet, repeated tokens and empty left or right shards.
        held = tuple(product((-7, 1, 6), (-4, 1, 5)))
        checks = 0
        for xs in combinations_with_replacement(held, 4):
            expected = attention(xs)
            for cut in range(len(xs) + 1):
                a, b = encode(forms, xs[:cut])
                c, d = encode(forms, xs[cut:])
                self.assertEqual((a + c) / (b + d), expected)
                checks += 1
        self.assertEqual(checks, 2475)

    def test_same_forward_summary_different_backward(self):
        # Equal scores. Different per-token derivatives w.r.t. natural logits.
        a, b = (0, 2), (1, 1)

        def observed(values):
            return sum(values), len(values)

        def gradient(values):
            m = Fraction(sum(values), len(values))
            return tuple((x - m) / len(values) for x in values)

        self.assertEqual(observed(a), observed(b))
        self.assertNotEqual(gradient(a), gradient(b))

    def test_log_mass_in_f32_can_erase_the_only_distinction(self):
        # Two zeros on the left and a one on the right, all scores equal.
        def f32(x):
            return unpack("f", pack("f", x))[0]

        score = 2**24
        left = f32(score + log(2))
        right = f32(score)
        self.assertEqual(left, right)
        self.assertEqual(1 / (1 + exp(left - right)), 0.5)
        # In a common shifted frame the two masses remain 2 and 1.
        self.assertEqual(1 / (1 + 2 * exp(score - score)), 1 / 3)
