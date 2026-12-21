"""Exercise the separation between a typed query plan and reading graph data."""

import unittest

from conformance.check_review import BO, SOURCE, TTL, X
from conformance.request import observe, prepare


class Preflight(unittest.TestCase):
    def setUp(self):
        self.reads = 0

        def read():
            self.reads += 1
            return TTL

        self.grants = {"./review.ttl": read}

    def test_graph_dependency_and_request_come_from_the_program(self):
        plan = prepare(SOURCE)
        self.assertEqual(self.reads, 0)
        self.assertEqual((plan.key, plan.match.snapshot.profile), (BO, "subclass"))
        self.assertEqual(plan.match.snapshot.read.resource, "./review.ttl")
        keys, missing, proofs = observe(plan, self.grants)
        self.assertEqual((len(keys), len(missing), len(proofs), self.reads), (7, 0, 2, 1))
        renamed = SOURCE.replace("ctx", "view").replace("works", "papers")
        self.assertEqual(prepare(renamed.replace("r: bo, w: b1", "w: ::b1, r: ::bo")), plan)
        self.assertEqual(prepare(" ".join(SOURCE.split())), plan)
        inactive = prepare(SOURCE.replace("subclass", "none"))
        keys, _, proofs = observe(inactive, self.grants)
        self.assertEqual((len(keys), len(proofs), self.reads), (5, 0, 2))
        other = prepare(SOURCE.replace("w: b1", "w: b2"))
        self.assertEqual(other.key, (X + "bo", X + "b2"))
        self.assertEqual(len(observe(other, self.grants)[2]), 1)

    def test_unsupported_programs_never_reach_a_reader(self):
        for old, new in [
            ("subclass", "anything"),
            ("r: bo", "x: bo"),
            ("r: bo", "r: bo, r: bo"),
            ("r: bo", "r: load(bo)"),
            ("match(ctx, works)", "match(works, ctx)"),
            ("match(ctx, works)", "match(rows, works)"),
            ("why(rows", "unknown(rows"),
            ("rows = match", "other = unsupported(ctx). rows = match"),
            ("rows = match", "bo = ctx. rows = match"),
            ("?r, ?w", "?r, ?w, ?neverBound"),
            ("author ?r", "author $r"),
            ("?r: Researcher.", "?r: Researcher. ?r == ?r."),
        ]:
            with self.subTest(new=new), self.assertRaises((ValueError, TypeError)):
                observe(prepare(SOURCE.replace(old, new)), self.grants)
        self.assertEqual(self.reads, 0)

    def test_no_resource_fallback_and_no_partial_snapshot(self):
        for resource in ("../review.ttl", "https://example.invalid/x", "/review.ttl"):
            plan = prepare(SOURCE.replace("./review.ttl", resource))
            with self.assertRaises(PermissionError):
                observe(plan, self.grants)
        self.assertEqual(self.reads, 0)
        with self.assertRaises(SyntaxError):
            observe(prepare(SOURCE), {"./review.ttl": lambda: TTL + "<urn:unfinished> "})

    def test_unproved_promises_survive_in_the_inspection_result(self):
        source = SOURCE.replace("pattern(?r,", "pattern(?r: Researcher,").replace(
            "?r: Researcher.", ""
        )
        no_cy = TTL.replace(":cy a :Researcher ;", ":cy")
        keys, missing, proofs = observe(prepare(source), {"./review.ttl": lambda: no_cy})
        self.assertEqual((len(keys), len(proofs)), (7, 2))
        self.assertEqual(set(missing), {(X + "cy", X + "c1")})
