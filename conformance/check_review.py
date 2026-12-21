"""Cross-check complete witnesses, proofs, graph identity and demand on the review case."""

import csv
import unittest
from collections import Counter
from dataclasses import replace
from itertools import permutations, product
from pathlib import Path
from typing import cast

import pyoxigraph as ox

from conformance.model import (
    SUB,
    TYPE,
    Context,
    Profile,
    Query,
    View,
    pattern_in,
    read_turtle,
    verify,
)

HERE = Path(__file__).resolve().parent
EXAMPLES = HERE.parent / "examples"
SOURCE = (EXAMPLES / "review.rdfx").read_text(encoding="utf-8")
TTL = (EXAMPLES / "review.ttl").read_text(encoding="utf-8")
FACTS = read_turtle(TTL)
X = "https://example.org/review/"
BO = (X + "bo", X + "b1")
LOGIC = BO[1], X + "topic", X + "logic"
GRAPHS = BO[1], X + "topic", X + "graphs"
CY = X + "cy", TYPE, X + "Researcher"
FELLOW = X + "Fellow", SUB, X + "Researcher"


def sparql(ctx: Context, columns="?r ?w ?t", distinct=True):
    # Independent property path and projection. Only ground IRI facts enter the store.
    db = ox.Store()
    db.extend(ox.Quad(*(ox.NamedNode(x) for x in row)) for row in ctx.occurrences)
    path = f"<{TYPE}>"
    if ctx.profile == "subclass":
        path += f"/<{SUB}>*"
    result = db.query(f"""
        PREFIX : <https://example.org/review/>
        SELECT {"DISTINCT" if distinct else ""} {columns} WHERE {{
            :q :optedIn ?r ; :topic ?t .
            ?r {path} :Researcher .
            ?w :author ?r ; :topic ?t .
        }}
    """)
    if not isinstance(result, ox.QuerySolutions):
        raise TypeError("expected a SELECT result")
    return [tuple(t.value for t in row if isinstance(t, ox.NamedNode)) for row in result]


def observations(view, query):
    # Compare by public schema and by topic, independent of private spelling/order.
    (topic,) = set(query.variables) - set(query.outputs)
    column = query.variables.index(topic)
    return Counter((*k, v[column]) for k, v in view.witnesses(query))


class Review(unittest.TestCase):
    def setUp(self):
        self.query = pattern_in(SOURCE)
        self.ctx = Context(FACTS, "subclass")

    def test_full_golden_answers_and_type_paths(self):
        with (HERE / "review.tsv").open(encoding="utf-8", newline="") as f:
            expected = Counter(
                (X + r, X + w, X + t, tuple(X + cls for cls in path.split()))
                for r, w, t, path in csv.reader(f, delimiter="\t")
                if r != "r"
            )
        q, view = self.query, View(self.ctx)
        (membership,) = [i for i, (_, p, _) in enumerate(q.atoms) if p == TYPE]
        results = Counter()
        for key in {k for k, _ in view.witnesses(q)}:
            for proof in view.explain(q, key):
                self.assertTrue(verify(self.ctx, q, key, proof))
                path = tuple(FACTS[i][2] for i in proof.paths[membership])
                results[(*key, proof.values[q.variables.index("?t")], path)] += 1
        self.assertEqual(results, expected)

    def test_revisions_and_profile(self):
        q = self.query
        self.assertEqual((q.outputs, len(q.atoms)), (("?r", "?w"), 5))
        for removed, profile, nkeys, nbind, why in (
            (set(), "subclass", 7, 9, {"graphs", "logic"}),
            ({LOGIC}, "subclass", 7, 8, {"graphs"}),
            ({LOGIC, GRAPHS}, "subclass", 6, 7, set()),
            (set(), "none", 5, 6, set()),
        ):
            ctx = Context(tuple(t for t in FACTS if t not in removed), cast(Profile, profile))
            view = View(ctx)
            raw = observations(view, q)
            self.assertEqual(raw, Counter(sparql(ctx)))
            keys = {row[:2] for row in raw}
            self.assertEqual(keys, set(sparql(ctx, "?r ?w")))
            self.assertEqual((len(keys), raw.total()), (nkeys, nbind))
            proofs = list(view.explain(q, BO))
            self.assertEqual(
                {p.values[q.variables.index("?t")] for p in proofs}, {X + t for t in why}
            )
            for p in proofs:
                self.assertTrue(verify(ctx, q, BO, p))
                self.assertIn(
                    ((BO[0], TYPE, X + "Fellow"), FELLOW),
                    [tuple(ctx.occurrences[i] for i in path) for path in p.paths],
                )
        self.assertEqual(len(sparql(self.ctx, "?r ?w", distinct=False)), 9)
        self.assertEqual(len(list(View(self.ctx).explain(q, BO))), 2)

    def test_every_single_retraction_with_different_engines(self):
        for i in range(len(FACTS)):
            for profile in ("none", "subclass"):
                ctx = Context(FACTS[:i] + FACTS[i + 1 :], profile)
                view = View(ctx)
                rows = observations(view, self.query)
                self.assertEqual(rows, Counter(sparql(ctx)), (i, profile))
                for key in {row[:2] for row in rows}:
                    proofs = list(view.explain(self.query, key))
                    self.assertEqual(len(proofs), sum(1 for row in rows if row[:2] == key))
                    self.assertTrue(all(verify(ctx, self.query, key, p) for p in proofs))

    def test_replay_rejects_stale_or_invalid_claims(self):
        q = self.query
        view = View(self.ctx)
        proof = next(view.explain(q, BO))
        self.assertTrue(verify(self.ctx, q, BO, proof))
        self.assertFalse(verify(Context(FACTS, "subclass"), q, BO, proof))
        self.assertFalse(verify(self.ctx, q, (BO[0], X + "b2"), proof))
        self.assertFalse(verify(self.ctx, replace(q, atoms=q.atoms[:-1]), BO, proof))
        self.assertFalse(verify(self.ctx, q, BO, replace(proof, paths=proof.paths[:-1])))
        self.assertFalse(verify(self.ctx, q, BO, replace(proof, values=proof.values[:-1])))
        for bad_path in [(), (-1,), (len(FACTS),), (FACTS.index(CY),), (FACTS.index(FELLOW),)]:
            paths = list(proof.paths)
            paths[next(i for i, p in enumerate(paths) if len(p) == 2)] = bad_path
            self.assertFalse(verify(self.ctx, q, BO, replace(proof, paths=tuple(paths))))
        none = Context(FACTS, "none")
        self.assertFalse(verify(none, q, BO, replace(proof, context=none)))
        # Even a well-formed proof is not evidence that every witness was returned.
        self.assertEqual(len(list(view.explain(q, BO))), 2)

    def test_duplicate_occurrences_and_type_paths_dont_multiply_witnesses(self):
        direct = BO[0], TYPE, X + "Researcher"
        with_alternatives = (*FACTS, GRAPHS, direct, (FELLOW[2], SUB, FELLOW[0]))
        view = View(Context(with_alternatives, "subclass"))
        self.assertEqual(len(view.sources[GRAPHS]), 2)
        self.assertEqual(len(view.path(direct)), 1)
        self.assertEqual(observations(view, self.query), Counter(sparql(view.ctx)))
        self.assertEqual(len(list(view.explain(self.query, BO))), 2)
        inherited = View(Context(tuple(t for t in with_alternatives if t != direct), "subclass"))
        self.assertEqual(len(inherited.path(direct)), 2)
        self.assertEqual(observations(inherited, self.query), observations(view, self.query))

    def test_invariance_and_scope(self):
        expected = observations(View(self.ctx), self.query)
        v = View(Context(tuple(reversed(FACTS)), "subclass"))
        changed = pattern_in(" ".join(SOURCE.replace("?t", "?private").split()))
        for atoms in permutations(changed.atoms):
            self.assertEqual(observations(v, replace(changed, atoms=atoms)), expected)
        split = pattern_in(SOURCE.replace("topic ?t }.", "topic ?other }.", 1))
        # Splitting the shared variable keeps the keys on this fixture but corrupts witnesses.
        actual = list(v.witnesses(split))
        self.assertEqual({k for k, _ in actual}, {row[:2] for row in expected})
        self.assertEqual(len(actual), 18)
        ctx = Context(
            (*FACTS, (X + "b3", X + "author", BO[0]), (X + "b3", X + "topic", X + "other")),
            "subclass",
        )
        self.assertEqual(len({k for k, _ in View(ctx).witnesses(self.query)}), 7)
        self.assertEqual(len({k for k, _ in View(ctx).witnesses(split)}), 8)

    def test_type_promise_does_not_filter(self):
        v = View(Context(tuple(t for t in FACTS if t != CY), "subclass"))
        prefix = f":: = <{X}>. "
        promised = pattern_in(prefix + "pattern(?r: Researcher) { q optedIn ?r. }.")
        selected = pattern_in(prefix + "pattern(?r) { q optedIn ?r. ?r: Researcher. }.")
        candidates = {k: v.missing(promised, k) for k, _ in v.witnesses(promised)}
        self.assertEqual(len(candidates), 4)
        self.assertEqual({k: g for k, g in candidates.items() if g}, {(X + "cy",): {CY}})
        self.assertEqual(
            {k for k, _ in v.witnesses(selected)},
            {k for k, issues in candidates.items() if not issues},
        )
        self.assertNotIn(CY, v.sources)

    def test_unbound_unsupported_and_structural_ambiguity(self):
        prefix = f":: = <{X}>. "
        for body in [
            "pattern(?x) {}.",
            "pattern(?x) { ?x == 4. }.",
            "pattern(?x) { ?x ?p ?y. }.",
            "pattern(?x: ?cls) { ?x: ?cls. }.",
        ]:
            with self.assertRaises(ValueError):
                pattern_in(prefix + body)
        header = pattern_in(prefix + "pattern(?x) { ?x: A, B. }.")
        triple = pattern_in(prefix + "pattern(?x) { ?x A B. }.")
        self.assertEqual(header.atoms, (("?x", TYPE, X + "A"), ("?x", TYPE, X + "B")))
        self.assertEqual(triple.atoms, (("?x", X + "A", X + "B"),))
        with self.assertRaises(ValueError):
            read_turtle('<urn:a> <urn:p> "Alice" .')
        with self.assertRaises(ValueError):
            Context(FACTS, cast(Profile, "full"))

    def test_qualified_predicates_are_not_class_headers(self):
        named = "org:: = <https://example.org/org>. "
        default = ":: = <urn:d:>. "
        t = pattern_in(named + default + "pattern(?x) { ?x ::p org::lab. ?x: ::C. }.")
        self.assertEqual(
            t.atoms, (("?x", "urn:d:p", "https://example.org/orglab"), ("?x", TYPE, "urn:d:C"))
        )
        self.assertEqual(
            pattern_in(named + "pattern(?x) { ?x <urn:d:p> org::lab. }.").atoms,
            t.atoms[:1],
        )
        for prefix in [named, default]:
            with self.assertRaises(ValueError):
                pattern_in(prefix + "pattern(?x) { ?x p org::lab. }.")
        with self.assertRaises(SyntaxError):
            pattern_in(named + named + default + "pattern(?x) { ?x p org::lab. }.")

    def test_empty_interface_and_repeated_variables(self):
        v = View(Context((("a", "p", "a"), ("a", "p", "b")), "none"))
        self.assertEqual(list(v.witnesses(Query((), ()))), [((), ())])
        q = Query((), (("?x", "p", "?x"),))
        self.assertEqual(list(v.witnesses(q)), [((), ("a",))])
        self.assertEqual(list(v.witnesses(Query((), (("a", "p", "c"),)))), [])

    def test_all_small_type_graphs_against_independent_closure(self):
        classes = ("a", "b", "c")
        edges = [("person", TYPE, c) for c in classes] + [
            (a, SUB, b) for a, b in product(classes, repeat=2)
        ]
        q = Query(("?c",), (("person", TYPE, "?c"),))
        for mask in range(1 << len(edges)):
            facts = tuple(t for i, t in enumerate(edges) if mask >> i & 1)
            env = Context(facts, "subclass")
            # Ground least fixed point with synchronous rounds, independent of BFS.
            known = {o for _, p, o in facts if p == TYPE}
            for _ in classes:
                known |= {b for a, p, b in facts if p == SUB and a in known}
            v = View(env)
            self.assertEqual({k[0] for k, _ in v.witnesses(q)}, known)
            for c in known:
                (proof,) = v.explain(q, (c,))
                self.assertTrue(verify(env, q, (c,), proof))

    def test_observed_store_loss_is_not_term_equality(self):
        parsed = list(ox.parse(path=HERE / "identity.ttl", format=ox.RdfFormat.TURTLE))
        db = ox.Store()
        db.extend(parsed)
        # Characterization of the pinned library. Revisit on dependency upgrades.
        self.assertEqual((len(parsed), len(set(parsed)), len(db)), (3, 2, 1))
