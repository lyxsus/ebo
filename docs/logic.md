# Rules as values

[Run the example](../examples/logic/rules.rdfx) with
`cargo run --locked -- run --checked examples/logic/rules.rdfx` or add
`--json` to inspect the complete evidence graph. The source uses an ordinary
snapshot, with native inference disabled.

```text
inherit = rule(
    [[?x, rdf::type, ?a], [?a, rdfs::subClassOf, ?b]],
    [?x, rdf::type, ?b]
).
policy = theory([inherit]).
result = derive(source, policy).
goal = [bo, rdf::type, Researcher].
proof = evidenceFor(result, goal).
ok = verifyEvidence(source, policy, goal, proof).
```

## Meaning

Optional annotations are `Clause`, `Theory`, `Derivation` and `Evidence`.
The CLI and language server recognize them without opening graph files.

- `rule(body, head)` makes a clause. The body is a list of triple templates
  or a single positive pattern. The head is one triple template. A term is
  a named IRI or a bare variable. Only variables occurring in the body may
  occur in the head. With a pattern, the head can use only public columns.
  Output annotations must be expressed as explicit body tests.
- Repeated variable names refer to one binding inside a rule. Each rule
  has its own scope. Triple lists also allow predicate variables, such as
  `rule([[?p, alias, ?q], [?x, ?p, ?y]], [?x, ?q, ?y])`. Ordinary graph
  literals remain ground. A clause can be passed to a function or
  constructed from ordinary argument values.
- `theory([a,b])` selects premises for a calculation. The order assigns
  rule numbers. The value itself gives no host permissions. Only callers
  that choose the theory should rely on its conclusions.
- `derive(snapshot, theory, budget: 1000000)` computes a finite least fixed
  point over one selected graph. Only IRI triples in uncanonicalized
  assertion views are admitted. Search indexes bound positions, joins on
  shared slots and publishes new facts in rounds. Firings must depend on
  the preceding frontier. Each firing is checked against earlier facts
  using [the M16 kernel](proofs.md). Cyclic inputs cannot justify unseeded
  facts. Budget exhaustion is an error and publishes no partial closure.
- `conclusions(result)` materializes all facts, including the initial
  assertions, into a new ordinary default graph. Query that graph with
  `match(snapshot(conclusions(result)), pattern)`. Use the original result
  for provenance. Materialization alone carries no proof or privilege.
- `evidenceFor(result, [subject, predicate, object])` returns positive
  evidence or `unknown`. A missing proof is never a proof of absence.
  `verifyEvidence(view, policy, goal, proof)` checks the same immutable
  snapshot instance, ordered theory and independently supplied goal. It
  validates direct supports and replays a complete primary proof.
  A fresh snapshot with identical triples has a different identity.
- The JSON evidence report keeps a graph of facts and every direct support
  from the **first round** in which that fact appeared. Common ancestors
  are shared. Given facts link to their assertion origins. Later or cyclic
  explanations are outside this policy. The linear proof chooses one
  support per node. Rule numbers come from this theory, distinct from
  the fixed M1 exchange profile.

Limits per invocation are 1,024 clauses, 32 premises per clause, 16,384
facts, 16,384 direct firings and at most 10,000,000 search units. A unit
is an index lookup or inspection of a candidate row. This is a bound on
search effort, separate from time and memory.

## RDF reflection

`reflect(rule)`, `reflect(theory)` and `reflect(proof)` produce inert
default graphs. With `meta:: = <urn:rdfx:logic:>.` the following query
counts immediate alternatives without expanding all proof combinations.

```text
roots = match(snapshot(reflect(proof)), pattern(?path) {
    ?proof meta::root ?goal.
    ?goal meta::support ?path.
}).
```

The vocabulary uses `kind` for Theory, Rule, Slot, Atom, Application and
Evidence. Rules have `head` and ordered `premise` links. Atoms have
`subject`, `predicate` and `object`. A slot has a `name` and a shared
identity within its clause. A theory has ordered `rule` links.
Evidence has `snapshot`, `goal`, `status` and, for a positive result,
`root`. Facts carry an `assertion` index or a `support` per firing,
with `ruleIndex` and ordered `input` links. Each ordered link passes
through a node with `index` and `value`. Description nodes are fresh
blank nodes. Importing, merging or editing these graphs cannot install a
rule or construct verified evidence.
