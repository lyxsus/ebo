# RDFx foundations for the first evaluator

**M1 implementation contract.** Run the read-only query and explanation in
[review.rdfx](../examples/review.rdfx) with `cargo run --locked -- run examples/review.rdfx`.
The [conformance suite](../conformance/README.md) checks the Rust evaluator
against a separate Python model. The later algebraic extensions below are
design proposals.

The central question for every implementation choice is **what must the
consumer still be able to observe, including after an allowed change?**

## Start from an answer

```text
:: = <https://example.org/review/>.
ctx = snapshot(load("./review.ttl"), infer: subclass).

works = pattern(?r, ?w) {
    q { optedIn ?r; topic ?t }.
    ?r: Researcher.
    ?w { author ?r; topic ?t }.
}.

rows = match(ctx, works).
why(rows, r: bo, w: b1).
```

Bo is a Fellow. Every Fellow in this view is a Researcher. Bo wrote b1.
The submitted paper q and b1 both cover graphs and logic. The answer
`(bo, b1)` has two topic witnesses. Removing one topic changes its explanation.
Removing the edge from Fellow to Researcher removes the answer in this fixture.
Neither edit changes the source program.

A query compiler needs the following information even if it uses a different
join order, drops intermediate columns or never materializes a table.

```text
public  r, w                 ordered output slots
local   t                    private to this use
atoms   optedIn(q, r)        topic(q, t)
        type(r, Researcher)
        author(w, r)         topic(w, t)
view    graph instance, revision, subclass profile
demand  distinct keys, complete topic witnesses on request,
        one grounded support path per atom per witness
```

The final two lines belong to the request. The same pattern can run against
another graph. The two occurrences of `t` denote one variable. Its identity is a
semantic constraint even when it never appears in a result column.

## The smallest useful algebra

For **positive conjunctive patterns**, three operations suffice once constants,
scoped variables and an empty conjunction are available.

1. **Apply an atom** to terms. Repeated variables require identical RDF terms.
2. **Conjoin** two expressions by joining compatible bindings. The empty
   conjunction has one empty binding.
3. **Project** an ordered interface, hiding the remaining variables. For
   membership, a key survives if at least one complete binding projects to it.

A network can store these as a list of atom instances, a mapping from each
argument occurrence to a slot or constant, and a list of visible slots.
Each atom and argument also carries a source range. A wire is just a shared
slot. There is no need for a VM instruction for every line in this table.

| Operation | How it follows | Boundary |
| --- | --- | --- |
| Share | Connect two ports to the same slot | A shared observation of one choice differs from two calls to a sampler |
| Substitute | Rebind a slot to a constant or another compatible slot after freshening locals | Check scope, sort, identity and resource use |
| Call a known pattern | Instantiate its body with fresh private slots and bind captures | Unknown code requires a callable interface and an implementation |
| Compose | Join the two uses on their intermediate slots, then hide those slots | Keep a witness or a way to reconstruct it if requested |
| Test membership | Bind the public slot of a unary predicate and ask for existence | Absence of positive evidence can leave an open-world claim unknown |
| Denote a value | Constrain one slot to one term | Extracting a unique value needs existence and uniqueness evidence |
| Leave a residual | Substitute known inputs, simplify justified parts and keep the unresolved network | Resumption must revalidate dependencies and authority |

This is the conjunctive query fragment described by
[Graphical Conjunctive Queries](https://arxiv.org/abs/1804.07626).
It is a useful minimum relative to these primitives. Arbitrary computation
can always be hidden inside a new atom. That would make counting primitives
uninformative.

**Public ports join by name at an explicit pattern conjunction.** A signature
fixes column order. Conjunction keeps left columns then previously unseen
right columns. `project` may reorder or hide visible columns. Reusing a pattern
freshens hidden variables even when the underlying computation is cached.
Captures like `$p` cross the boundary only through a resolved lexical binder.

```text
onTopic(t) = pattern(?r, ?w) { ?w { author ?r; topic $t }. }.
same = project(onTopic(graphs) & onTopic(logic), ?r).
apart = project(onTopic(graphs), ?r) & project(onTopic(logic), ?r).
```

In the [reviewer pool](../examples/queries/witnesses.rdfx), `same` finds Bo and
Cy. `apart` also finds Di and Eli. The latter allows the two papers to coincide.
It never requires them to differ. A distinctness constraint would be additional.

### Where the three operations stop

- A fixed positive body is monotone under insertion. It cannot express an
  anti-join or a maximum count. Alternatives need a union or an equivalent
  operation. A union of two unrelated predicates has no single conjunction
  expressing it on every graph.
- Connecting outputs to inputs specifies an equation. Selecting a solution
  needs a policy. In [recursion](../examples/queries/recursion.rdfx) the loop
  at d is self-consistent but unreachable. Positive, finite recursion can
  use a least fixed point. General equations may have many solutions, no
  solutions or no terminating search.
- A known function may lower to a functional relation in one direction.
  Exposing the relation never supplies an efficient inverse. `x² = 9` over
  integers has two solutions. `x² = 2` has none. Leave a residual when an
  operation lacks a supported direction, domain or sufficient budget.
- For a finite family of callable values, use a code identity plus captured
  environment and a checked application relation. Freshen the body's locals
  per call. Keep a sampled function's identity shared across all uses of that
  draw. General higher-order recursion still needs evaluation rules and limits.
- An RDF description of a process can be stored and copied. A process may
  consume a single-use resource, communicate or depend on time. Require separate
  evidence for copying, discarding, reordering and retrying those operations.

## One expression language, different questions

An expression has a resolved meaning and a requested use. Keep IRIs, values,
relations, claims and executable plans distinguishable in the internal types.
A lexical function, a type-valued function and a pattern factory can share the
same binding and application syntax. An IRI for a class becomes a membership
test only under a specified view.

| Form | Question or effect |
| --- | --- |
| `bo: Researcher.` in data | Assert an RDF type triple |
| `?r: Researcher.` in a pattern body | Select bindings supported by the view |
| `pattern(?r: Researcher) { q optedIn ?r. }` | Check a promise about every produced binding |
| A shape targeting Researcher | Select focus nodes in a data view, then evaluate specified constraints |
| `Fellow <: Researcher` | Ask about inclusion in a declared theory |
| `Fellow rdfs::subClassOf Researcher.` | Assert a schema triple |

**Output policy in [M1](../README.md#what-runs-in-m1) and [M4](reasoning.md).** A hint never inserts a triple or silently
removes a row. Preserve every candidate in an inspection result with unmet
obligations. Release a result as fully checked only after all applicable
promises have evidence. An unhinted expression has no such promise. In
[hints](../examples/queries/hints.rdfx), removing Cy's type leaves four
candidates, one unproved promise and three matches for the explicit body
condition. Do not report Cy as a non-Researcher. A guarantee for one snapshot
does not establish a theorem about every future graph.

Represent positive support, explicit refutation, unresolved knowledge and
inconsistent premises distinctly. Keep unsupported operations, exhausted
budgets, stale evidence, invalid input and denied access on a separate
execution status. A completed query with zero matches is a successful result.
A SHACL violation is a validation result. None of these statuses licenses the
compiler to assert an unrelated fact.

### Context and substitutability

A request carries a resolved program revision, graph and vocabulary identities,
inference profile, observation, allowed future operations, arithmetic policy,
and any necessary resource or effect contract. Most M1 requests need only
one view, one projection and a fixed explanation policy.

For exact observations, substitute `B` for `A` when every permitted input and
continuation under the assumptions gives the same requested observations.
For a one-way guarantee, require preservation in the stated direction.
Reusing a fact in a positive proof needs soundness. Replacing a complete
enumeration also needs coverage. Under negation the direction can reverse.

An equality valid in one context may fail under a stronger observer. Joining
`works & works` preserves the seven projected keys. Freshening its two private
topics yields 13 complete bindings instead of nine. Dropping the second use
is valid for membership and loses explanation data. An optimizer can still
reuse one materialized relation and reconstruct the two-witness product lazily.

Use three separate checks for a proposed connection.

1. **Information.** Do the available facts imply the consumer's requirements?
   Can the consumer distinguish inputs that look identical to the producer?
2. **Implementation.** Is there a supported operation in the requested direction,
   with the required termination, precision, placement and resource behavior?
3. **Authority.** Does the host grant this particular read, write or invocation
   now? A fact describing authority cannot supply it.

For total correctness of a step, pull its required postcondition back to
the inputs for which the step can execute, terminates and every possible
outcome satisfies that postcondition. Include relevant traces and failures.
Then `wp(F followed by G, R) = wp(F, wp(G, R))`.
This follows the [weakest precondition approach](https://www.cs.utexas.edu/~EWD/transcriptions/EWD04xx/EWD472.html).
For a fixed protocol, an admissible replacement can accept weaker input
assumptions and provide stronger guarantees. Preservation of additional
observations must be checked explicitly.

Search may propose a connection or additional evidence. A small checker
replays the claim under a fixed context. The host authorizes effects separately.
Untrusted graph assertions, a successful finite challenge and a learned
score can all propose candidates. Each still needs the evidence appropriate to
its claim. [Discovery](discovery.md) gives constructive methods and counterexamples.

## The first Rust implementation

### 1. Resolve one file offline

Retain the lossless syntax tree. Lower complete nodes to a source-linked
representation. Diagnose unsupported forms at their own spans before any I/O.
A reference to a file is data until an explicit execution request binds a
reader. Parse, lint, hover and index operations must stay usable without it.

- Use different identities for lexical bindings, pattern slots, captures,
  namespace values and RDF terms. Allocate fresh slot IDs on instantiation.
  Preserve occurrence ranges when several ports share a slot.
- In RDF positions, resolve literal names through concrete vocabularies.
  `::x` explicitly selects the default. If a bare name could also be a lexical
  reference, require disambiguation with `::x` or a capture in a pattern.
  In ordinary expressions resolve lexical bindings first. Resolve the
  profile label in `infer: subclass` in the supported profile vocabulary.
  Diagnose an unknown or ambiguous name.
- Construct vocabulary IRIs by exact concatenation. Never insert a separator
  or fetch a vocabulary. A bare unresolved RDF name needs a declared or host
  default. File location is separate from RDF identity.
- One colon belongs to the class header. Two colons can start the predicate in
  `?x ::p org::lab.` Preserve syntax kinds through lowering. Child count alone
  cannot tell `?x: A, B.` from `?x A B.`
- Begin with named definitions, references, the four calls in the example,
  one finite ground IRI graph, positive fixed-predicate patterns, class headers,
  and ordered projection. Check each call's arity and labels. Reject an unbound
  projected variable. Other valid syntax can receive an unsupported diagnostic.

### 2. Admit a complete graph snapshot

Have the host resolve the local Turtle dependency relative to its RDFx source
through a scoped reader. The language core can accept a dependency identity,
revision and bytes. A failed or truncated parse must leave the previous
snapshot intact. Supply a Turtle base only by explicit policy.

Keep the following identities separate.

| Identity | What it distinguishes |
| --- | --- |
| RDF term | IRI spelling, blank node within an instance, or literal lexical form with datatype and language information |
| Assertion occurrence | Document instance and emission ordinal, plus a span where available |
| Graph fact | Graph and triple, with a set of supporting occurrences |
| Derivation | Profile, rule and premises grounding a conclusion |
| Witness | Complete assignment of this pattern instance including private slots |
| Answer key | Logical query identity, ordered output schema and projected RDF terms |
| Observation revision | Resolved query revision, input snapshot, profile, request and dependency versions |

Follow [RDF term equality](https://www.w3.org/TR/rdf11-concepts/#section-Graph-Literal).
The strings `"01"^^xsd::integer` and `"1"^^xsd::integer` can denote one
integer and remain distinct terms. Parser events from the tested Rust Turtle
reader preserve them. The candidate Python store collapsed this fixture.
Keep ingestion and the source-of-truth term dictionary independent of
value-optimizing stores. Record occurrence ordinals when a reader provides
no per-triple source span. Do not fabricate offsets.

For M1, reject inputs outside the admitted fragment with a clear diagnostic.
The [M2 reader](data.md) uses a graph catalogue, dataset-scoped blank nodes
and the explicit `rdfx-data/0.2` profile. A term's local integer ID must
never silently change its meaning across snapshots.

### 3. Prove membership in one declared profile

`none` uses asserted triples. `subclass` additionally derives
`type(s,B)` from `type(s,A)` and an asserted `subClassOf(A,B)` until stable.
This is repeated [RDFS rule rdfs9](https://www.w3.org/TR/rdf11-mt/#rdfs-entailment).
It does not infer arbitrary schema triples, domain, range, equality or OWL
restrictions. The explicit ground triple pattern must see the same type view
as its class-header spelling.

For a fixed class, walk subclass edges backward once and retain a shortest
successor per reachable class. Join this set with asserted types, keeping one
shortest path per subject. Break ties deterministically by RDF terms then
source occurrence. Another path can support the same membership. Retain the
assertions and recompute after edits before attempting incremental maintenance.

A variable class such as `?s: ?class.` can expose every superclass. In that
case Rust walks forward from the sorted direct memberships and saves one
predecessor edge per new membership. This avoids a separate reverse traversal
per class. Both strategies break shortest-path ties by the sequence of
forward IRIs and then the earliest occurrence of each assertion.

A path proves one membership. Certifying the whole class extension needs two
directions. Give the target height zero. Each other listed class must have an
edge to a class exactly one level closer. Require every edge into the listed set to
start in it, with source height at most the target height plus one. Finally
check the subjects against every asserted type in the trusted snapshot.
Descending paths exclude circular inventions. Closure excludes omissions.
The edge inequalities and actual paths certify shortest lengths. This is a
small instance of the broader idea of [checking Datalog reasoning](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ITP.2025.36).

### 4. Match and explain

Start with indexed joins over ground terms. Preserve the repeated-variable
test within a single atom as well as across atoms. A no-column pattern has
one empty key when satisfied and zero keys otherwise. For M1 return distinct
keys, keeping the signature's column order. When comparing to SPARQL, request
`DISTINCT` on the same columns. [SPARQL solution multiplicity](https://www.w3.org/TR/sparql11-query/#DuplicateSolutions)
has a different default.

The following is an internal interface sketch. It adds no keywords.

```text
resolve(fileRevision)                         -> program | diagnostics
requirements(program, request)                -> obligations with spans
observe(program, view, request)               -> result | incomplete | error
explain(resultRevision, answerKey)            -> witnesses with grounded proofs
verify(view, query, answerKey, witnessProof)   -> valid | invalid
```

A successful `match` need not store every proof eagerly. Pin the view or
return a stale revision diagnostic. To explain a selected row, bind its
visible slots first, enumerate every distinct full witness and provide one
grounded support path per atom. Check the projected key, slot consistency,
query identity, snapshot, profile and every source reference. This promises
all topic witnesses, with one path apiece for type support. Listing all
possible derivations can be [unbounded on cyclic graphs](https://proceedings.kr.org/2022/10/kr2022-0010-bourgaux-et-al.pdf).

A checker for one witness cannot certify completeness of an entire join.
M1 uses the reference evaluation and cross-engine tests for coverage. Treat
a missing row as absent from this computed view. Explain a failed condition
only with evidence for that snapshot. An incomplete search must return its
reason. Never turn a timeout into an empty answer.

An editor may retain selection by logical query and key over compatible
edits. Reissue proof requests for the new revision and discard stale responses.
Only the host may commit an action against the current authorized view.

### 5. Keep later theories behind the same questions

The [M4 validator](reasoning.md#validation-support-table) names its target
view and preserves focus node, path, component and evidence. In [targets](../examples/reasoning/targets.rdfx),
range inference creates a focus node. In [aliases](../examples/reasoning/aliases.rdfx),
two equal OWL RL materializations diverge after retracting an assertion.
In [anonymous](../examples/reasoning/anonymous.rdfx), collapsing blank nodes
changes a count. Compare [SHACL targets and constraints](https://www.w3.org/TR/shacl/).

[OWL existential restrictions](https://www.w3.org/TR/owl2-direct-semantics/)
allow an element of the interpretation to witness an existential without
identifying a particular named company. A request for an addressable company,
a proof that some company exists and a SHACL check of the graph's explicit
values have different evidence requirements.

## Build sequence and stop conditions

1. Lower the existing Rust tree into resolved slots, atoms and calls with
   spans. Golden-test the five conditions, three slots, two public columns,
   namespace ambiguity and diagnostics before introducing evaluation.
2. Add an in-memory graph reader and immutable views. Test duplicate assertion
   origins, malformed suffixes, unsupported terms, disabled access, missing
   dependencies and source-relative paths from another working directory.
3. Implement the class traversal and a simple join evaluator. Compare every
   row and supported path to [review.tsv](../conformance/review.tsv), then
   compare all 33 single retractions under both profiles.
4. Add explicit execution and explanation through a thin CLI. Test wrong
   keys, stale revisions, cycles, input permutation and evidence-only changes.
   Keep the offline editor client on the same analysis interface.

These gates are covered by the Rust tests and the [executable comparison](../conformance/compare_evaluator.py).
See the [architecture](architecture.md) for the public interfaces. VM design,
persistent storage layout, a general solver, portable proofs and accelerator
placement remain open.
