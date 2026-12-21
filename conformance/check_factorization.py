"""Propose a conditional product from the resolved variable occurrences."""

import unittest
from collections import defaultdict
from dataclasses import replace
from itertools import permutations, product

from conformance.check_plans import Target, covers
from conformance.check_review import FACTS, SOURCE, observations
from conformance.model import TYPE, Context, Query, View, pattern_in


def center(q):
    """Recognize a small star. Splitting the leaves with a cross edge is unsound."""
    if len(q.outputs) != 2 or len(q.variables) != 3 or q.promises:
        return None
    ports = [set(atom) & set(q.variables) for atom in q.atoms]
    if any(not p for p in ports):
        return None
    if any(p == TYPE and o.startswith("?") for _, p, o in q.atoms):
        return None
    pairs = {frozenset(p) for p in ports if len(p) == 2}
    for pivot in q.outputs:
        if pairs == {frozenset({pivot, v}) for v in q.variables if v != pivot}:
            return pivot
    return None


def factor(ctx, q):
    """For each center value intersect the leaf domains separately."""
    pivot = center(q)
    if pivot is None:
        raise ValueError("use general joins")
    (public,) = set(q.outputs) - {pivot}
    (private,) = set(q.variables) - set(q.outputs)
    unary = defaultdict(list)
    binary = defaultdict(list)
    for s, p, o in q.atoms:
        if p == TYPE:
            target = Target(ctx, o)
            if not covers(ctx, o, target):
                raise ValueError("uncertified membership")
            unary[s].append(set(target.members))
        elif s.startswith("?") and o.startswith("?") and s != o:
            edges = defaultdict(set)
            for a, pred, b in ctx.occurrences:
                if pred == p:
                    k, v = (a, b) if s == pivot else (b, a)
                    edges[k].add(v)
            binary[o if s == pivot else s].append(edges)
        else:
            var = s if s.startswith("?") else o
            unary[var].append(
                {
                    a if s == var else b
                    for a, pred, b in ctx.occurrences
                    if pred == p
                    and (s == var or s == a)
                    and (o == var or o == b)
                    and (s != o or a == b)
                }
            )

    centers = set.intersection(
        *(set(by_center) for leaf in binary.values() for by_center in leaf),
        *unary[pivot],
    )
    permitted = {v: set.intersection(*tests) for v, tests in unary.items() if tests}

    def values(v, k):
        choices = set.intersection(*(bucket[k] for bucket in binary[v]))
        # Avoid copying a large global filter once per center.
        return choices & permitted[v] if v in permitted else choices

    keys = {}
    for k in centers:
        support = frozenset(values(private, k))
        if support:
            for v in values(public, k):
                key = (k, v) if q.outputs[0] == pivot else (v, k)
                keys[key] = support
    return keys


def flattened(ctx, q):
    return {(*key, witness) for key, group in factor(ctx, q).items() for witness in group}


class Factors(unittest.TestCase):
    def test_query_shape_drives_discovery(self):
        q = pattern_in(SOURCE)
        self.assertEqual(center(q), "?w")
        ctx = Context(FACTS, "subclass")
        expected = set(observations(View(ctx), q))
        for atoms in permutations(q.atoms):
            other = replace(q, atoms=atoms)
            self.assertEqual(flattened(ctx, other), expected)
        for profile in ("subclass", "none"):
            for i in range(len(FACTS)):
                ctx = Context(FACTS[:i] + FACTS[i + 1 :], profile)
                self.assertEqual(flattened(ctx, q), set(observations(View(ctx), q)))
        cross = replace(q, atoms=(*q.atoms, ("?r", "urn:interestedIn", "?t")))
        self.assertIsNone(center(cross))
        with self.assertRaises(ValueError):
            factor(ctx, cross)

    def test_all_two_by_two_star_instances(self):
        q = Query(("?p", "?x"), (("?x", "a", "?p"), ("?p", "b", "?y")))
        rows = tuple(product(("one", "two"), ("a", "b"), ("one", "two")))
        for mask in range(1 << len(rows)):
            ctx = Context(tuple(row for i, row in enumerate(rows) if mask >> i & 1), "none")
            self.assertEqual(flattened(ctx, q), set(observations(View(ctx), q)))

    def test_a_thousand_rows_share_one_support_set(self):
        n = 1024
        q = Query(("?x", "?p"), (("?x", "a", "?p"), ("?p", "b", "?y")))
        facts = [(str(i), "a", "paper") for i in range(n)]
        facts += [("paper", "b", str(i)) for i in range(n)]
        found = factor(Context(tuple(facts), "none"), q)
        self.assertEqual(len(found), n)
        self.assertEqual(len({id(s) for s in found.values()}), 1)
        self.assertEqual(sum(map(len, found.values())), n**2)
