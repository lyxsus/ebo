# RDFx by example

**Start with [review.rdfx](review.rdfx).** A reviewer wrote two papers. One of them covers both subjects of the submitted paper. How many works should the reviewer get credit for? [The Turtle fixture](review.ttl) makes the difference observable.

From the repository root, run the review program, verify two datasets and inspect the syntax.

```sh
cargo run --locked -- run examples/review.rdfx
cargo run --locked -- run --json examples/review.rdfx
cargo run --locked -- run examples/queries/witnesses.rdfx
cargo run --locked -- run examples/queries/shortlist.rdfx
cargo run --locked -- run examples/queries/dataset.rdfx
cargo run --locked -- run --select Fellow examples/names/cycle-a.rdfx
cargo run --locked -- doc examples/queries/library.rdfx
cargo run --locked -- roundtrip --check examples/data.rdfx
cargo run --locked -- roundtrip examples/data/sources.rdfx | cmp - examples/data/sources.rdfx
cargo run --locked -- export --format trig examples/data/sources.rdfx
uv run --locked python grammar.py examples/review.rdfx --tree
uv run --locked python grammar.py --start dataset examples/data/sources.rdfx
uv run --locked python -m unittest -v
```

**What works today.** [Review](review.rdfx) runs end to end in Rust, including `why`. See the [M1 execution boundary](../README.md#what-runs-in-m1). All ten [data examples](#data-only-files) round-trip in Rust. The [M3 guide](../docs/modules.md) covers module loading, dataset queries, pattern algebra, grouping, edits and `whyNot`. Comments beginning with `# Expect` describe intended behavior across the wider grammar. The [M4 guide](../docs/reasoning.md) covers typed contracts, inference, validation and proof traces. The [M5 guide](../docs/solving.md) covers `reduce`, `solve`, `least` and guarded rewrites. The [M6 guide](../docs/exchange.md) covers inert expressions, immutable revisions and maintained projections. The [M7 guide](../docs/planning.md) covers physical plans and numerical contracts. The [M8 guide](../docs/neural.md) runs the frame, model, gradient and attention examples. The [M9 guide](../docs/interactive.md) covers local replay, keyed views and action receipts. The [M10 guide](../docs/checked-discovery.md) explains finite summaries, protocols and their certificates. The [M11 guide](../docs/live.md) follows a live shortlist, explanations, model inputs and actions. The [reference tests](../test_examples.py) check selected expectations independently using Python.

Each example stands alone except for explicit dependencies. Several use the same vocabulary with different facts. In particular, [data.rdfx](data.rdfx) gives Bo two employers to exercise validation, whereas the review fixture gives Bo just one.

## One story, seven stops

1. [Retrieve the evidence](review.rdfx). Nine matches project to seven reviewer–work pairs. The projection hides the topic but keeps it available to an explanation.
2. [Move the projection](queries/witnesses.rdfx). Requiring one shared paper gives a different answer from allowing one paper per topic.
3. [Apply the review policy](queries/shortlist.rdfx). Require two distinct works, an opt-in, evidence of class membership and no author or employer conflict.
4. [Encode the reviewer features](neural/frame.rdfx). This diagnostic frame includes all four reviewers **before** conflicts. The actual ranking path must filter first.
5. [Make a correction](queries/what-if.rdfx). Removing the first matching topic changes a proof. Removing the second deletes a row.
6. [Update the assignment view](ui/assignment.rdfx). Removing a different fact drops Bo below the threshold. Eli keeps the same key.
7. [Watch the full policy](ui/live.rdfx). Keep paper counts, conflict checks, explanations and authorized model inputs in sync over six revisions.

| Reviewer | Topic witnesses | Works | Both topics on one work | Shortlist reason |
| --- | ---: | ---: | --- | --- |
| Bo | 3 | 2 | Yes | Fellow implies Researcher |
| Cy | 2 | 1 | Yes | Below two works |
| Di | 2 | 2 | No | Shares Ada's employer |
| Eli | 2 | 2 | No | Eligible |

## Data-only files

Use `roundtrip --check` for dataset identity and `check --start dataset` for syntax.
The [data profile](../docs/data.md) preserves these messages and descriptions as inert RDF.
A successful round trip makes no claim about model execution, validation or UI behavior.

| Example | What to inspect |
| --- | --- |
| [Records and shapes](data.rdfx) | Multiple classes, comma vs list, a reifier and an empty graph |
| [Identity](data/identity.rdfx) | Repeated blanks, lexical integers, a directed language string and duplicate stops |
| [Sources](data/sources.rdfx) | Two assertions, an unasserted claim, nested triple terms and a shared blank node |
| [Ontology](data/ontology.rdfx) | Separate graphs for an ontology, shapes and staff |
| [Travel itinerary](data/itinerary.rdfx) | Language tags, datetimes, nested contacts and revisiting the same station |
| [Code as data](data/program.rdfx) | An inert RDF expression graph with one binder used twice |
| [Concrete vocabularies](names/defaults.rdfx) | Explicit default lookup, a URN and exact concatenation |
| [Tensor frame](neural/frame.rdfx) | Row keys, feature axes, model revision and gradient return route |
| [Card revisions](ui/cards.rdfx) | Logical identity across snapshots and stale action handling |
| [Neural hypothesis](ui/hypotheses.rdfx) | A scored suggestion cannot assert its own conclusion |

## Programs

Use the default program entry. Namespaces resolve vocabulary. Imports link code. The URL in the remote example intentionally cannot resolve.

### Names and modules

- [Overview](names/overview.rdfx) imports [people](names/people.rdfx) and passes an algebra as a function argument. Use `link` to inspect it. Use `run` to evaluate `math::norm` and `math::add`.
- [Templates](names/templates.rdfx) uses a computed vocabulary and a dynamic key. [Shadowing](names/shadow.rdfx) distinguishes a parameter, the default IRI and a re-export.
- [Collisions](names/collisions.rdfx) preserves source paths for a unique binding and exposes an ambiguity. [Instances](names/instances.rdfx) distinguishes sharing a module from creating a fresh dataset.
- [Cycle A](names/cycle-a.rdfx) and [cycle B](names/cycle-b.rdfx) distinguish a grounded export, an unresolved forwarding loop and a strict cycle.
- [Traversal](names/traversal.rdfx) keeps multi-valued properties in a graph pattern. Whether qualification should support paths is open.

### Queries

- [Dataset queries](queries/dataset.rdfx) shares a blank across patterns, selects named graphs and compares typed literals by RDF identity.
- [Review](review.rdfx) and [expression sampler](expressions.rdfx) show the surface language.
- [Library](queries/library.rdfx) exports reusable patterns to [shortlist](queries/shortlist.rdfx) and [witnesses](queries/witnesses.rdfx) through a local module binding.
- [Hints](queries/hints.rdfx) removes Cy's type evidence. It returns four candidates with one unmet promise and three filtered matches. The command exits 1 with E004.
- [What if](queries/what-if.rdfx) compares immutable graph versions. [Live](queries/live.rdfx) maintains the same query across deletions and an insertion. [Recursion](queries/recursion.rdfx) isolates a disconnected self-loop. [Closure](queries/closure.rdfx) follows RDFS-derived edges and solves a capacity constraint.
- [Remote dependency](queries/remote.rdfx) exercises offline parsing and a missing-module diagnostic.

### OWL, SHACL and types

Run these with `rdfx run --json`. Add `--checked` to stop at an unmet promise or validation failure.

- [Contracts](reasoning/contracts.rdfx) checks a structural type on a value, a function call and a query result. Inspect the evidence for both Bo and the employer.
- [Inference](reasoning/inference.rdfx) compares RDFS and OWL views, then explains the newly matched reviewer.
- [Reports](reasoning/reports.rdfx) queries a validation result as an RDF graph.
- [Scoped validation](reasoning/scoped.rdfx) chooses named data, schema and policy graphs, then tests a removal.

- [Anonymous employers](reasoning/anonymous.rdfx) and [aliases](reasoning/aliases.rdfx) show two ways logical equivalence can lose storage behavior.
- [Existence](reasoning/existence.rdfx) separates an existential promise from a named witness.
- [Qualified counts](reasoning/qualified.rdfx) combines a qualified minimum with exclusive contact methods.
- [Targets](reasoning/targets.rdfx) adds a validation obligation by deriving a class.
- [Variance](reasoning/variance.rdfx) reverses the subtype question for validator inputs.

### Logic and mathematics

- [Open questions](math/open.rdfx) solves for a threshold. [Reduction](math/reduction.rdfx) resumes a shared partial expression.
- [Domains](math/domains.rdfx) varies the meaning of a scalar equation. [Matrix](math/matrix.rdfx) yields one answer, infinitely many or none.
- [Constraints](math/constraints.rdfx) runs a typed equation both ways, swaps free variables and checks integer divisibility. [Search](math/search.rdfx) retries an exhausted request and restricts an unsupported cubic to a finite range. Run it in inspection mode.
- [Contraction](math/contraction.rdfx) changes the algebra and retains the work axis long enough to count distinct works.
- [Adjoint](math/adjoint.rdfx) separates transposition, adjunction and inversion.
- [Logic](math/logic.rdfx) derives implication in a finite model. [Binders](math/binders.rdfx) preserves a free variable. [Exchange](math/exchange.rdfx) quotes a function with an explicit capture.

### Compiler questions

- [Replacement](compiler/replacement.rdfx) finds an edit that distinguishes two currently valid records.
- [Observations](compiler/observations.rdfx) derives state counts and linear dimensions from the operations a consumer may perform.
- [Rank](compiler/rank.rdfx) needs 64 deterministic states and 42 linear coordinates. Two mixtures with identical marginals give opposite answers.
- [One policy end to end](compiler/pipeline.rdfx) compares the compiled plan, edit-aware index, worker placement and ranked live view across the same graph edits.
- [Graph scoring and training](neural/device.rdfx) runs a sparse contraction, checks the model and takes an authorized in-memory gradient step.
- [Repeated updates](neural/fit.rdfx) trains on the same graph for three steps, binding labels to the new score receipt each time.
- [Merge weights](neural/merge.rdfx) executes a discovered exact pooling rule and checks the direct calculation.
- [Distribute reads](compiler/distributed.rdfx) places a checked policy across three workers. A separate [host grant](compiler/workers.json) allows local process execution.
- [Represent sets](compiler/represent.rdfx) chooses a data layout from observations and edits. [Retain a decision](compiler/retain.rdfx) separates two identical decisions with one change.
- [Execution](compiler/execute.rdfx) runs checked trees for membership, witness counts and policy decisions. [Delivery script](compiler/delivery.json) exercises retries and rejection of stale replies.
- [Query contract](compiler/contract.rdfx) checks evidence coverage, witness multiplicity, batch reads, correlated inputs and pending retries.
- [Footprint](compiler/footprint.rdfx) exposes a typed, portable function for the [pinned read-only comparison](../docs/checked-discovery.md#compare-a-pinned-operation-with-transdisco).
- [Reuse](compiler/reuse.rdfx) preserves the keys and changes the private witnesses. [Certainty](queries/certain.rdfx) shows why projecting a witness before comparing cases matters.
- [Guarded cancellation](compiler/guarded.rdfx) proves a law, applies it once, and discharges its remaining obligations in `why(answer)`.
- [Laws](compiler/laws.rdfx) separates claims from evidence. [Placement](compiler/placement.rdfx) executes two contraction orders. [Plans](compiler/plans.rdfx) measures admissible CPU kernels against pairwise enumeration.
- [Processes](compiler/processes.rdfx) tests whether measurement changes an ideal circuit. This is a future boundary case.

### Neural communication and views

- [Axes](neural/axes.rdfx) repairs an input permutation. [Routing](neural/routing.rdfx) merges identical feature rows and sums the returning gradients.
- [Edits](neural/edits.rdfx) turns three graph revisions into count matrices. Bo’s score changes even while the answer keys stay the same. The [host test](../docs/neural.md#from-graph-edits-to-gradients) checks the resulting messages and gradients.
- [Messages](neural/messages.rdfx) scores a frame with a host-supplied [model](neural/scorer.json), keys the backward pass and queries an inert proposal.
- [Backward contract](neural/backward.rdfx) gives equal forward outputs and different updates.
- [Attention](neural/attention.rdfx) needs one extra scalar per nonempty pool. [Stable merge](neural/stable.rdfx) works with log mass.
- [Rounding](neural/rounding.rdfx) exposes a precision failure when the absolute log mass is too large for binary32 to retain the difference.
- [Shared choice](neural/shared-choice.rdfx) preserves a sampled function across two calls. [Top two](neural/top-two.rdfx) defeats every score-only repair.
- [Live shortlist](ui/live.rdfx) uses the [local ranker](ui/ranker.json) on eligible reviewers. Its [action trace](ui/live-trace.json) rechecks three stale intents and retries an approved one. [Run both views](../docs/live.md).
- [Action trace](ui/trace.json) exercises cancellation, denial, delayed responses and retries in a temporary journal. [Replay it locally](../docs/interactive.md#replay-a-local-action).
- [Review card](ui/review.rdfx) rechallenges a stale selection. [Assignment](ui/assignment.rdfx) combines symbolic filtering, a model invocation and keyed updates.

## Deliberate syntax failures

Each file contains one broken statement and a repair hint. Try `uv run --locked python grammar.py examples/invalid/binding.rdfx`. A nonzero exit is expected.

| Broken examples | Repair |
| --- | --- |
| [Missing colon](invalid/colon.rdfx), [missing separator](invalid/separator.rdfx) | Restore the class colon or property separator |
| [Union in a header](invalid/class-union.rdfx), [graph hole](invalid/graph-hole.rdfx) | Use an expression or a pattern |
| [Binding vs constraint](invalid/binding.rdfx), [chained comparison](invalid/comparison.rdfx) | Use equality or two comparisons joined by conjunction |
| [Free capture](invalid/capture.rdfx), [duplicate projection](invalid/outputs.rdfx) | Restore scope or choose a distinct output name |

A SHACL violation, an inconsistent goal, an unavailable solver and an empty match are all legitimate things to express. Their sources belong with the positive files.

## Rules and evidence

[Rules and evidence](logic/rules.rdfx) uses the review graph, derives seven
answer pairs and queries the two alternative supports for Bo and b1 as RDF.

[Six RDFS rules](logic/rdfs.rdfx) and [scalar type analysis](logic/types.rdfx)
are importable libraries. [Self-hosted reasoning](logic/selfhost.rdfx)
demonstrates a domain-derived type, a typed expression, an error and an
unresolved cycle.

[Scalar program](logic/scalar.rdfx) is a source file for the self-hosted
typechecker. Compare its inferred type with the ordinary `run` result.

[Discover shortcuts](logic/discovery.rdfx) specializes predicate slots from
examples, rejects misleading aliases and replays optimized answers in the
original theory.

[The scalar compiler](logic/compiler.rdfx) imports the typing theory and
emits code through rules. [Inspect instructions and wiring](logic/emit.rdfx)
with ordinary RDFx queries.
