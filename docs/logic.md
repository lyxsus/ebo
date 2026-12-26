# Rules as values

[Run the example](../examples/logic/rules.ebo) with
`cargo run --locked -- run --checked examples/logic/rules.ebo` or add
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
  `match(snapshot(conclusions(result)), pattern)`. Within one evaluation the
  graph remembers its derivation, so `why` shows the rules and first sources
  of each conclusion. This also holds after `|`, `add` and further `derive`
  calls. A graph returned by a parallel worker or read from a file has no
  derivation. Membership alone carries no proof or privilege.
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

`reflect(rule)`, `reflect(theory)`, `reflect(result)` and `reflect(proof)`
produce inert default graphs. With `meta:: = <urn:ebo:logic:>.` the following query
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
through a node with `index` and `value`. Each fact in a proof also points at
its statement with the standard `rdf:reifies`, which does not assert it.
`reflect(result)` describes a whole derivation. It has `snapshot`, `theory`
and a `conclusion` link per new fact, and all proofs share one node per
fact. Description nodes are fresh blank nodes. Importing, merging or editing these graphs cannot install a
rule or construct verified evidence.

### Answers to `why`

`why(rows)` explains every row, and `why(rows, r: ::bo)` explains every row
that agrees with the given columns. Naming every column selects one row and
also reports why a missing row is absent. `whyNot` always needs every column.
Rows, cards and a watch work the same way.

A fact that a rule derived is marked `derived by rules`. The numbered facts
below it lead from the original statements to the conclusion, with each rule
written out. In JSON these facts are the `lineage` of the step.

`reflect(why(rows))` describes these answers. An `Explanation` has a
`status`, one `binding` per column with `name` and `value`, and a `witness`
per proof. A witness has ordered `step` links to a `Match`, `Count` or
`Absence`. A match has its private bindings, ordered `premise` facts and any
type `check` with its `result`. A fact inferred by the snapshot has a
`support` with a `ruleName`. A fact derived by a rule program has a `support`
with a `ruleIndex` and a link to the `rule`. A fact or step used by several rows is described
once. No matching row gives an empty graph for a partial key and an `Unknown`
status for a complete one. `whyNot`, paths and calculations are not accepted.

## Save facts, conclusions and proofs

```sh
cargo run --locked -- save examples/logic/rules.ebo run review.trig
```

`ebo save PROGRAM NAME OUTPUT.trig` evaluates one name in checked mode and
writes one new TriG file. It never replaces a file. The name must hold a
derivation, one `evidenceFor` result, or `why` over rows. The file contains

- every source graph, with its named graphs, quoted triples and blank nodes
- the new facts in `<urn:ebo:logic:conclusions>`. For a single proof or a
  `why` answer, only the inferred facts that it uses
- the reflected proofs in `<urn:ebo:logic:proofs>`, including the theory for
  a derivation or its evidence

If the source already has a graph with one of these names, it stays as it is
and the new graph gets the suffix `:2`, then `:3`. An answer that joins
several snapshots combines their source graphs. If a rule program read the
conclusions of an earlier one, the file has the first source facts and the
proofs of both. Snapshot labels in the proof
graph give the path of a loaded file inside the project and its digest.

`load("./review.trig")` reads the file again. Its default graph holds the
source facts alone, so the same rules can run on it. A loaded proof is a
description. Run `derive` and `verifyEvidence` again to establish a result.
Loading TriG preserves empty named graphs, including those named by blank
nodes. Use `graphEntries` to see the complete list.
