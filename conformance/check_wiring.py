"""Search for wiring, then require an independently replayable containment proof."""

import unittest
from collections import Counter
from dataclasses import replace
from itertools import combinations, product
from math import prod

from conformance.check_review import FACTS, X
from conformance.model import Context, Query, View

type Mapping = dict[str, str]


def proves_subset(left: Query, right: Query, mapping: Mapping) -> bool:
    """Check left ⊆ right on all ground IRI graphs. Map right into left.

    The fragment uses one fixed graph view, set projection, no promises and
    the same named interface. A failed check gives no permission to optimize.
    """
    if left.outputs != right.outputs or left.promises or right.promises:
        return False
    if set(mapping) != set(right.variables):
        return False
    if any(mapping[x] != x for x in right.outputs):
        return False
    return all(tuple(mapping.get(x, x) for x in atom) in left.atoms for atom in right.atoms)


def search(left: Query, right: Query) -> Mapping | None:
    """Tiny exhaustive proposer. This search is outside the trusted checker."""
    terms = sorted({x for s, _, o in left.atoms for x in (s, o)})
    hidden = sorted(set(right.variables) - set(right.outputs))
    for values in product(terms, repeat=len(hidden)):
        mapping = {x: x for x in right.outputs} | dict(zip(hidden, values, strict=True))
        if proves_subset(left, right, mapping):
            return mapping
    return None


def freeze(query: Query):
    """Canonical database for the left query, with a fresh IRI for each variable."""
    used = {x for atom in query.atoms for x in atom}
    labels = {}
    for name in query.variables:
        iri = "urn:frozen:" + name[1:]
        while iri in used:
            iri += "_"
        labels[name] = iri
        used.add(iri)
    facts = tuple(tuple(labels.get(x, x) for x in atom) for atom in query.atoms)
    return Context(facts, "none"), tuple(labels[x] for x in query.outputs)


def partitions(prefix="0"):
    if len(prefix) == 4:
        yield prefix
        return
    for i in range(int(max(prefix)) + 2):
        yield from partitions(prefix + str(i))


def network(wiring):
    a, g, b, l = ("?p" + c for c in wiring)
    return Query(
        ("?r",),
        (
            (a, X + "author", "?r"),
            (g, X + "topic", X + "graphs"),
            (b, X + "author", "?r"),
            (l, X + "topic", X + "logic"),
        ),
    )


def multiplicity(wiring, flags):
    """Independent evaluation. Each bit is a paper, each wire intersects its ports."""
    author, graphs, logic = flags
    valid = {}
    for wire, mask in zip(wiring, (author, graphs, author, logic), strict=True):
        valid[wire] = valid.get(wire, mask) & mask
    return prod(mask.bit_count() for mask in valid.values())


def ground(flags):
    out = []
    for i, (p, o) in enumerate((("author", "bo"), ("topic", "graphs"), ("topic", "logic"))):
        for j in range(3):
            if flags[i] & (1 << j):
                out.append((X + str(j), X + p, X + o))
    return Context(tuple(out), "none")


WIRES = tuple(partitions())
QUERIES = {w: network(w) for w in WIRES}
CASES = tuple(product(range(8), repeat=3))


class Wiring(unittest.TestCase):
    def test_all_ordered_pairs_have_a_checked_map_or_a_real_counterexample(self):
        signatures = {w: {x for x in CASES if multiplicity(w, x)} for w in WIRES}
        includes = 0
        for i, left in QUERIES.items():
            graph, key = freeze(left)
            view = View(graph)
            self.assertTrue(list(view.witnesses(left, key)))
            for j, right in QUERIES.items():
                proof = search(left, right)
                holds = proof is not None
                self.assertEqual(holds, signatures[i] <= signatures[j], (i, j))
                self.assertEqual(holds, bool(list(view.witnesses(right, key))), (i, j))
                if holds:
                    includes += 1
                    self.assertTrue(proves_subset(left, right, proof))
                    self.assertFalse(proves_subset(left, right, proof | {"?r": "?p0"}))
                    self.assertFalse(proves_subset(left, right, proof | {"?p0": "urn:forged"}))
        self.assertEqual(includes, 107)

    def test_projection_and_count_have_different_laws(self):
        self.assertEqual(len(WIRES), 15)
        table = {w: tuple(multiplicity(w, x) for x in CASES) for w in WIRES}
        self.assertEqual(len({tuple(map(bool, row)) for row in table.values()}), 6)
        self.assertEqual(len(set(table.values())), 11)
        for index, cases in enumerate(CASES):
            view = View(ground(cases))
            for w, query in QUERIES.items():
                self.assertEqual(sum(1 for _ in view.witnesses(query)), table[w][index], (w, cases))

    def test_find_smallest_number_of_probes_and_keep_ambiguity(self):
        pool = [(X + x,) for x in ("bo", "cy", "di", "eli")]
        view = View(Context(FACTS, "none"))
        counts = {}
        for w, query in QUERIES.items():
            by_person = Counter(k for k, _ in view.witnesses(query))
            counts[w] = tuple(by_person[k] for k in pool)
        self.assertEqual(len(set(counts.values())), 11)
        candidates = {w for w, row in counts.items() if all(row)}
        self.assertEqual(len(candidates), 12)
        # Ask the target as an oracle. Collapse probes with the same rejected candidates.
        challenges = {}
        for flags in sorted(CASES, key=lambda x: sum(n.bit_count() for n in x)):
            desired = bool(multiplicity("0011", flags))
            rejected = frozenset(w for w in candidates if bool(multiplicity(w, flags)) != desired)
            challenges.setdefault(rejected, flags)
        distinguishable = set().union(*challenges)
        self.assertNotIn(frozenset(distinguishable), challenges)
        pairs = [
            (challenges[a], challenges[b])
            for a, b in combinations(challenges, 2)
            if a | b == distinguishable
        ]
        best = min(pairs, key=lambda pair: sum(n.bit_count() for x in pair for n in x))
        self.assertEqual(best, ((1, 1, 2), (1, 2, 3)))
        self.assertEqual(candidates - distinguishable, {"0011", "0110"})
        for i, j in [("0011", "0110"), ("0000", "0010")]:
            self.assertIsNotNone(search(QUERIES[i], QUERIES[j]))
            self.assertIsNotNone(search(QUERIES[j], QUERIES[i]))
        self.assertEqual(counts["0000"], (1, 1, 0, 0))
        self.assertEqual(counts["0010"], (2, 1, 0, 0))

    def test_fragment_checks_before_issuing_a_certificate(self):
        q = QUERIES["0011"]
        mapping = {x: x for x in q.variables}
        promised = replace(q, promises=(("?r", X + "Researcher"),))
        self.assertFalse(proves_subset(q, promised, mapping))
        self.assertFalse(proves_subset(q, replace(q, outputs=()), mapping))
        # Containment is directional. One paper implies two possibly shared witnesses.
        same = QUERIES["0000"]
        self.assertIsNotNone(search(same, q))
        self.assertIsNone(search(q, same))
        # A mapped variable can be a constant. The reverse would be invalid.
        constant = Query(("?r",), (("urn:frozen:r", X + "author", "?r"),))
        broad = Query(("?r",), (("?p", X + "author", "?r"),))
        self.assertIsNotNone(search(constant, broad))
        self.assertIsNone(search(broad, constant))
        ctx, key = freeze(constant)
        self.assertNotEqual(ctx.occurrences[0][0], key[0])
