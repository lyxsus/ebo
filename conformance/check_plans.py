"""Work and storage counts for competing plans. No wall-clock claims."""

import unittest
from collections import Counter, defaultdict, deque
from itertools import product

from conformance.check_review import BO, FACTS, SOURCE, X
from conformance.model import SUB, TYPE, Certificate, Context, Query, View, pattern_in, verify


class Target:
    """One reverse traversal per requested class. No global type expansion."""

    def __init__(self, ctx, target):
        self.ctx = ctx
        self.target = target
        children = defaultdict(list)
        for i, (a, p, b) in enumerate(ctx.occurrences):
            if p == SUB and ctx.profile == "subclass":
                children[b].append((a, i))
        self.next = {}
        self.dist = dist = {target: 0}
        queue = deque([target])
        while queue:
            cls = queue.popleft()
            for child, i in sorted(children[cls]):
                if child not in dist:
                    self.next[child] = i
                    dist[child] = dist[cls] + 1
                    queue.append(child)
        self.members = {}
        for i, (s, p, c) in enumerate(ctx.occurrences):
            if p == TYPE and c in dist:
                choice = dist[c], c, i
                if s not in self.members or choice < self.members[s]:
                    self.members[s] = choice

    def path(self, subject):
        _, c, i = self.members[subject]
        yield i
        while c != self.target:
            edge = self.next[c]
            yield edge
            c = self.ctx.occurrences[edge][2]


def covers(ctx, target, plan):
    """Check grounded paths AND closure from raw facts. No search or BFS."""
    if ctx is not plan.ctx or target != plan.target or plan.dist.get(target) != 0:
        return False
    if any(type(d) is not int or d < 0 for d in plan.dist.values()):
        return False
    if set(plan.next) != set(plan.dist) - {target}:
        return False
    if ctx.profile == "none" and plan.next:
        return False
    for child, i in plan.next.items():
        if type(i) is not int or not 0 <= i < len(ctx.occurrences):
            return False
        s, p, parent = ctx.occurrences[i]
        if s != child or p != SUB or parent not in plan.dist:
            return False
        if plan.dist[s] != plan.dist[parent] + 1:
            return False

    # Every incoming edge to a reachable class must be accounted for, with
    # no shorter route omitted. Also check all direct source supports.
    members = {}
    for i, (s, p, o) in enumerate(ctx.occurrences):
        if o in plan.dist:
            if (
                p == SUB
                and ctx.profile == "subclass"
                and (s not in plan.dist or plan.dist[s] > plan.dist[o] + 1)
            ):
                return False
            if p == TYPE:
                choice = plan.dist[o], o, i
                members[s] = min(members.get(s, choice), choice)
    return members == plan.members


def work(view, query, *, key=None, reorder=True):
    stats = Counter()
    witnesses = set(view.witnesses(query, key, stats=stats, reorder=reorder))
    return witnesses, stats["visits"]


def university(n):
    for i in range(n):
        r, w, t = f"urn:r{i}", f"urn:w{i}", f"urn:t{i}"
        yield X + "q", X + "optedIn", r
        yield X + "q", X + "topic", t
        yield r, TYPE, X + "Researcher"
        yield w, X + "author", r
        yield w, X + "topic", t


class Plans(unittest.TestCase):
    def test_reverse_reachability_and_path_replay(self):
        classes = ("a", "b", "c")
        edges = [("person", TYPE, c) for c in classes] + [
            (a, SUB, b) for a, b in product(classes, repeat=2)
        ]
        for mask in range(1 << len(edges)):
            ctx = Context(tuple(e for i, e in enumerate(edges) if mask >> i & 1), "subclass")
            view = View(ctx)
            for c in classes:
                target = Target(ctx, c)
                self.assertTrue(covers(ctx, c, target))
                fact = ("person", TYPE, c)
                self.assertEqual("person" in target.members, fact in view.index)
                if "person" in target.members:
                    query = Query((), (fact,))
                    chain = tuple(target.path("person"))
                    self.assertEqual(len(chain), len(view.path(fact)))
                    self.assertTrue(verify(ctx, query, (), Certificate(ctx, query, (), (chain,))))
        self.assertNotIn(BO[0], Target(Context(FACTS, "none"), X + "Researcher").members)

    def test_coverage_rejects_omissions_shortcuts_and_circular_support(self):
        ctx = Context(
            (
                ("a", SUB, "b"),
                ("b", SUB, "t"),
                ("a", SUB, "t"),
                ("c", SUB, "c"),
                ("p", TYPE, "a"),
                ("q", TYPE, "b"),
            ),
            "subclass",
        )
        for profile in ("none", "subclass"):
            checked = Context(ctx.occurrences, profile)
            self.assertTrue(covers(checked, "t", Target(checked, "t")))
        plan = Target(ctx, "t")
        self.assertTrue(covers(ctx, "t", plan))
        self.assertFalse(covers(Context(ctx.occurrences, "subclass"), "t", plan))
        del plan.members["q"]
        self.assertFalse(covers(ctx, "t", plan))
        del plan.dist["b"], plan.next["b"]
        self.assertFalse(covers(ctx, "t", plan))

        plan = Target(ctx, "t")
        plan.next["a"], plan.dist["a"], plan.members["p"] = 0, 2, (2, "a", 4)
        self.assertFalse(covers(ctx, "t", plan))
        plan = Target(ctx, "t")
        plan.next["c"], plan.dist["c"] = 3, 1
        self.assertFalse(covers(ctx, "t", plan))

    def test_chain_storage(self):
        n = 128
        types = [(f"urn:p{i}", TYPE, f"urn:c{i}") for i in range(n)]
        chain = [(f"urn:c{i}", SUB, f"urn:c{i + 1}") for i in range(n - 1)]
        ctx = Context(tuple(types + chain), "subclass")
        view = View(ctx)
        target = Target(ctx, f"urn:c{n - 1}")
        self.assertEqual(len(types) + len(view.parent), 8256)
        self.assertEqual((len(target.members), len(target.next)), (128, 127))
        self.assertEqual(len(list(target.path("urn:p0"))), n)

    def test_bound_why_and_join_order(self):
        q = pattern_in(SOURCE)
        for n in (8, 32, 128):
            v = View(Context(tuple(university(n)), "none"))
            actual, greedy = work(v, q)
            reference, source = work(v, q, reorder=False)
            self.assertEqual(actual, reference)
            self.assertEqual(len(actual), n)
            self.assertEqual((source, greedy), (3 * n * n + 2 * n, 5 * n))
            one, visits = work(v, q, key=("urn:r0", "urn:w0"))
            self.assertEqual(len(one), 1)
            self.assertEqual(visits, 5)

    def test_greedy_is_not_a_universal_law(self):
        # One independent output column, two sets sharing a private variable.
        # x has the smallest bucket. The two larger sets have just one common value.
        q = Query(("?x",), (("q", "A", "?x"), ("q", "B", "?y"), ("q", "C", "?y")))
        alternative = Query(q.outputs, (q.atoms[1], q.atoms[2], q.atoms[0]))
        for n in (8, 32, 128):
            rows = [("q", "A", str(i)) for i in range(n)]
            rows += [("q", "B", str(i)) for i in range(n + 1)]
            rows += [("q", "C", str(i)) for i in range(n, 2 * n + 2)]
            view = View(Context(tuple(rows), "none"))
            a, greedy = work(view, q)
            b, connected = work(view, alternative, reorder=False)
            self.assertEqual(a, b)
            self.assertEqual(len(a), n)
            self.assertEqual((greedy, connected), (n * n + 3 * n, 2 * n + 2))
