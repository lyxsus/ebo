"""FiniteSet observer boundaries for interactive results, independent of Rust."""

import unittest
from itertools import combinations, permutations

# Two keys, each with two named assertions. Order models arrival, not RDF order.
SLOTS = ("a1", "a2", "b1", "b2")
HISTORIES = [p for n in range(5) for p in permutations(SLOTS, n)]
DELETIONS = [frozenset(c) for n in range(5) for c in combinations(SLOTS, n)]


def keys(history):
    return frozenset(ticket[0] for ticket in history)


def bitmap(history):
    return sum(1 << i for i, k in enumerate("ab") if k in keys(history))


def counts(history):
    return tuple(sum(t[0] == k for t in history) for k in "ab")


def future(history):
    return tuple(keys(set(history) - removed) for removed in DELETIONS)


def conflict(encode, observe):
    """Return a concrete obstruction to any deterministic decoder."""
    seen = {}
    for history in HISTORIES:
        old = seen.setdefault(encode(history), history)
        if observe(old) != observe(history):
            return old, history
    return None


class ViewContracts(unittest.TestCase):
    def test_five_observers_on_the_same_named_assertions(self):
        views = [
            lambda h: len(keys(h)),
            keys,
            lambda h: tuple(dict.fromkeys(t[0] for t in h)),
            counts,
            future,
        ]
        self.assertEqual(len(HISTORIES), 65)
        self.assertEqual([len({f(h) for h in HISTORIES}) for f in views], [3, 4, 5, 9, 16])
        self.assertIsNone(conflict(bitmap, keys))
        self.assertIsNotNone(conflict(bitmap, counts))
        self.assertIsNotNone(conflict(bitmap, views[2]))
        self.assertEqual(conflict(counts, future), (("a1",), ("a2",)))
        self.assertIsNone(conflict(frozenset, future))

    def test_exact_decoders_and_a_checked_prediction_share_one_contract(self):
        # The index and residual query can inspect the source. The prediction
        # is a proposed positive certificate, never an authority for absence.
        for h in HISTORIES:
            index = {k: [t for t in h if t[0] == k] for k in "ab"}
            bits = bitmap(h)
            for i, k in enumerate("ab"):
                expected = k in keys(h)
                self.assertEqual(bool(bits & (1 << i)), expected)
                self.assertEqual(bool(index[k]), expected)
                self.assertEqual(any(t[0] == k for t in h), expected)
                for proposal in (*SLOTS, None):
                    valid = proposal in h and proposal[0] == k
                    answer = True if valid else bool(index[k])
                    self.assertEqual(answer, expected)

    def test_absence_requires_coverage_and_freshness(self):
        def lookup(h, k, complete, current):
            if not current:
                return None
            if k in keys(h):
                return True
            return False if complete else None

        self.assertIsNone(lookup(("a1",), "b", False, True))
        self.assertIsNone(lookup(("a1",), "a", True, False))
        self.assertIs(lookup(("a1",), "a", False, True), True)
        self.assertIs(lookup(("a1",), "b", True, True), False)
