"""Multilinear lineage on a fixed dictionary of optional assertion occurrences.

A mask is a set of facts. Its monomial is one iff all those facts are present.
The empty mask denotes the constant 1. This small exact oracle can still blow up.
"""

from collections import Counter, defaultdict
from functools import cache, reduce
from itertools import chain

from conformance.model import SUB, TYPE, Query, View

type Poly = dict[int, int]


def terms(p: Poly) -> Poly:
    return {mask: c for mask, c in p.items() if c}


def both(p: Poly, q: Poly) -> Poly:
    out = Counter()
    for a, x in p.items():
        for b, y in q.items():
            out[a | b] += x * y  # Boolean inputs satisfy x² = x.
    return terms(out)


def either(p: Poly, q: Poly) -> Poly:
    out = Counter(p)
    out.update(q)
    out.subtract(both(p, q))
    return terms(out)


def subsets(mask: int):
    original = mask
    while mask:
        yield mask
        mask = (mask - 1) & original
    yield 0


def complement_variables(p: Poly, limit=4096) -> Poly:
    """Substitute x = 1 - y. Insertions set the corresponding y to zero."""
    out = Counter()
    for mask, c in p.items():
        if 1 << mask.bit_count() > limit:
            raise OverflowError("expand the expression only within the monomial budget")
        for sub in subsets(mask):
            out[sub] += c * (-1) ** sub.bit_count()
    return terms(out)


def evaluate(p: Poly, world: int) -> int:
    return sum(c for mask, c in p.items() if mask & world == mask)


def restrict(p: Poly, bit: int, present: bool) -> Poly:
    """Partially evaluate a single fact. Combining equal terms may cancel them."""
    out = Counter()
    for mask, c in p.items():
        if present or not mask & bit:
            out[mask & ~bit] += c
    return terms(out)


def lineage(view: View, query: Query):
    """Enumerate witnesses once on the union graph. Expand ALL type alternatives."""
    if query.promises:
        raise ValueError("output obligations are a separate observation")
    support = {
        row: reduce(either, ({1 << i: 1} for i in origins), {})
        for row, origins in view.sources.items()
    }
    if view.ctx.profile == "subclass":
        edges = [(a, b, p) for (a, pred, b), p in support.items() if pred == SUB]
        # Synchronous monotone propagation. A simple path uses at most |edges| hops.
        for _ in edges:
            prev = support.copy()
            for (s, pred, t), proof in prev.items():
                if pred != TYPE:
                    continue
                for source, target, edge in edges:
                    if source == t:
                        key = (s, TYPE, target)
                        support[key] = either(support.get(key, {}), both(proof, edge))
            if prev == support:
                break
    result = defaultdict(list)
    for key, values in view.witnesses(query):
        env = dict(zip(query.variables, values, strict=True))
        proofs = (support[env.get(s, s), p, env.get(o, o)] for s, p, o in query.atoms)
        result[key].append(reduce(both, proofs, {0: 1}))
    return dict(result)


def projected(witnesses):
    return {k: reduce(either, alternatives, {}) for k, alternatives in witnesses.items()}


def downset_size(masks):
    """Count the union of power sets by splitting on one variable. Includes the unit."""

    @cache
    def visit(family):
        maximal = {a for a in family if not any(a != b and a & b == a for b in family)}
        if len(maximal) == 1:
            return 1 << next(iter(maximal)).bit_count()
        first, second, *_ = sorted(maximal)
        difference = first ^ second
        bit = difference & -difference
        absent = frozenset(m & ~bit for m in maximal)
        present = frozenset(m & ~bit for m in maximal if m & bit)
        return visit(absent) + visit(present)

    return visit(frozenset(masks) | {0})


def dimensions(goals: tuple[Poly, ...]):
    """Nonconstant coordinates for arbitrary normalized mixtures. Each edit is public."""
    positive = set(chain.from_iterable(goals)) - {0}
    negative = set(chain.from_iterable(complement_variables(p) for p in goals)) - {0}
    return {"remove": len(positive), "add": len(negative), "mutable": downset_size(positive) - 1}
