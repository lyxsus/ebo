"""Read a count consumer, synthesize a representation and check its update maps."""

import unittest
from dataclasses import replace
from fractions import Fraction
from itertools import product
from pathlib import Path

from lark import Token, Tree

from conformance.affine import apply, certifies, pull, synthesize
from grammar import parse

ROOT = Path(__file__).resolve().parents[1]


def count_consumer(source):
    """Restricted recognition of keys = [...] and accepts(s) = count(s) <= n."""
    tree = parse(source)

    def node(item, kind):
        return isinstance(item, Tree) and item.data == kind

    def local(item):
        return (
            node(item, "ref")
            and isinstance(item.children[0], Token)
            and item.children[0].type == "NAME"
        )

    (definition,) = [
        d
        for d in tree.find_data("definition")
        if node(d.children[0], "call")
        and local(d.children[0].children[0])
        and d.children[0].children[0].children == ["accepts"]
    ]
    (keys,) = [
        d.children[1]
        for d in tree.find_data("definition")
        if len(d.children) == 2 and local(d.children[0]) and d.children[0].children == ["keys"]
    ]
    if not node(keys, "list_expr") or not all(local(k) for k in keys.children):
        raise ValueError("expected literal keys")
    names = tuple(str(k.children[0]) for k in keys.children)
    head, comparison = definition.children
    if not node(comparison, "compare") or comparison.children[1] != "<=":
        raise ValueError("unsupported count observation")
    lhs, _, bound = comparison.children
    if (
        not node(lhs, "call")
        or not local(lhs.children[0])
        or lhs.children[0].children != ["count"]
        or lhs.children[1:] != head.children[1:]
        or len(head.children) != 2
        or not local(head.children[1])
        or not isinstance(bound, Token)
        or bound.type != "NUMBER"
        or not str(bound).isdigit()
        or len(set(names)) != len(names)
    ):
        raise ValueError("unsupported count observation")
    threshold = int(bound)
    return names, lambda values: int(len(values) <= threshold)


def sets(names):
    return [
        frozenset(k for k, keep in zip(names, flags, strict=True) if keep)
        for flags in product([False, True], repeat=len(names))
    ]


def transitions(names, worlds, mode):
    result = {}
    for k in names:
        if mode >= 1:
            result["+" + k] = tuple(worlds.index(w | {k}) for w in worlds)
        if mode >= 2:
            result["-" + k] = tuple(worlds.index(w - {k}) for w in worlds)
    return result


def histories(names, worlds, mode, goal):
    # Independent check. For these edits only, the last operation on each key suffices.
    for operations in product(range(mode + 1), repeat=len(names)):
        add = {k for k, v in zip(names, operations, strict=True) if v == 1}
        delete = {k for k, v in zip(names, operations, strict=True) if v == 2}
        yield len(add) + len(delete), tuple(goal[worlds.index((w | add) - delete)] for w in worlds)


class Observations(unittest.TestCase):
    def test_extract_policy_and_discover_update_laws(self):
        source = (ROOT / "examples/compiler/observations.rdfx").read_text()
        names, accepts = count_consumer(source)
        self.assertEqual(names, ("west", "lab", "east", "north"))
        worlds = sets(names)
        alias = {"west", "lab"}
        # Small explicit views. Rebuild after editing assertions, without calling an OWL engine.
        views = [
            (lambda s: s, [2, 6, 16]),
            (lambda s: s | alias if s & alias else s, [2, 4, 16]),
            (lambda s: (s - alias) | {"west"} if s & alias else s, [2, 5, 16]),
        ]
        for view, expected in views:
            goal = tuple(accepts(view(s)) for s in worlds)
            for mode, size in enumerate(expected):
                edits = transitions(names, worlds, mode)
                plan = synthesize((goal,), edits)
                self.assertTrue(certifies(plan, (goal,), edits))
                self.assertEqual((len(plan.states), len(plan.basis) - 1), (size, size - 1))
                reference = tuple(histories(names, worlds, mode, goal))
                for a, b in product(range(len(worlds)), repeat=2):
                    minimum = min((k for k, r in reference if r[a] != r[b]), default=None)
                    witness = plan.distinguish(a, b)
                    if witness is None:
                        self.assertIsNone(minimum)
                    else:
                        word, index = witness
                        self.assertEqual((index, len(word)), (0, minimum))
                        replay = goal
                        for name in reversed(word):
                            replay = pull(replay, edits[name])
                        self.assertNotEqual(replay[a], replay[b])
        # Change the source expression without changing the host policy.
        _, no_values = count_consumer(source.replace("<= 1", "<= 0"))
        altered = tuple(no_values(s) for s in worlds)
        self.assertEqual(len(synthesize((altered,), transitions(names, worlds, 1)).states), 2)
        for wrong in ["unknown(s)", "count(t)", "x", "1"]:
            with self.assertRaises(ValueError):
                count_consumer(source.replace("count(s)", wrong))
        with self.assertRaises(ValueError):
            count_consumer(source.replace("west, lab", "west, 1"))

    def test_reject_wrong_minimality_and_invalid_execution_domains(self):
        goal = ((1, 0, 0),)
        edits = {"next": (1, 2, 0)}
        plan = synthesize(goal, edits)
        self.assertTrue(certifies(plan, goal, edits))
        for forged in [
            replace(plan, inverse=plan.inverse[::-1]),
            replace(plan, columns=(0, 1, 1)),
            replace(plan, origins=(*plan.origins[:-1], (("bad",), 0))),
            replace(plan, origins=(*plan.origins[:-1], ((), 0))),
            replace(plan, decoder=((0, 0, 0),)),
        ]:
            self.assertFalse(certifies(forged, goal, edits))
        for invalid in [(-1, 1, 0), (1, 1), (0, 1, 3), (True, 1, 0)]:
            with self.assertRaises(ValueError):
                synthesize(goal, {"next": invalid})
            self.assertFalse(certifies(plan, goal, {"next": invalid}))
        constant = ((Fraction(2, 3),) * 3,)
        trivial = synthesize(constant, edits)
        self.assertEqual(len(trivial.basis), 1)
        self.assertTrue(certifies(trivial, constant, edits))

    def test_exact_marginals_do_not_preserve_a_joint_observation(self):
        # Observe the first of two hidden bits. A swap exposes the other one.
        worlds = tuple(product((0, 1), repeat=2))
        swap = {"swap": tuple(worlds.index((y, x)) for x, y in worlds)}
        goal = tuple(x for x, _ in worlds)
        plan = synthesize((goal,), swap)
        self.assertEqual((len(plan.states), len(plan.basis) - 1), (4, 2))
        self.assertTrue(certifies(plan, (goal,), swap))
        self.assertFalse(
            certifies(
                replace(plan, updates={"swap": ((1, 0, 0), (0, 1, 0), (0, 0, 1))}), (goal,), swap
            )
        )
        half = Fraction(1, 2)
        a, b = (half, 0, 0, half), (0, half, half, 0)
        self.assertEqual(apply(plan.basis, a), apply(plan.basis, b))
        same = tuple(int(x == y) for x, y in worlds)
        joint = synthesize((goal, same), swap)
        self.assertEqual(len(joint.basis) - 1, 3)
        self.assertEqual((apply((same,), a), apply((same,), b)), ((1,), (0,)))

    def test_reusing_the_same_unknown_function_needs_extra_measurements(self):
        for n, before, after in [(2, 2, 3), (3, 6, 12), (4, 12, 24)]:
            functions = tuple(product(range(n), repeat=n))
            # Outcome 0 is redundant because exactly one outcome occurs.
            single = tuple(
                tuple(int(f[x] == y) for f in functions) for x in range(n) for y in range(1, n)
            )
            double = tuple(
                tuple(int(f[f[x]] == y) for f in functions) for x in range(n) for y in range(1, n)
            )
            self.assertEqual(len(synthesize(single, {}).basis) - 1, before)
            plan = synthesize(single + double, {})
            self.assertEqual(len(plan.basis) - 1, after)
            self.assertTrue(certifies(plan, single + double, {}))
            if n == 2:
                # Check what the algorithm picked, without including a product in its search.
                self.assertEqual(plan.basis[-1], tuple(f[0] * f[1] for f in functions))
                self.assertEqual(plan.decoder[-1], (0, 1, 1, -1))
                tested = 0
                for weights in product(range(9), repeat=4):
                    if sum(weights) != 8:
                        continue
                    w = tuple(Fraction(k, 8) for k in weights)
                    self.assertEqual(
                        apply(plan.decoder, apply(plan.basis, w)), apply(single + double, w)
                    )
                    tested += 1
                self.assertEqual(tested, 165)
