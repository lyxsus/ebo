# Ebo by example

**New to Ebo?** [Start with Hello World, file I/O and a local HTTP server](quickstart/README.md).

Run the [greeting](quickstart/hello.ebo), [copy text](quickstart/copy.ebo), or serve the [hello route](quickstart/server.ebo) with its [initial dataset](quickstart/server-data.ebo).

For an RDF database written in Ebo, see the [claims database](../integration/polyview/README.md). For HTTP framing and routing, see the [TCP server walkthrough](../docs/http-server.md).

[Query DBpedia live][live-dbpedia] from the Playground. The [Ebo source](dbpedia/live.ebo) requests one country lookup. Read the query before sending it. The [two-triple example](https://lyxsus.github.io/ebo/playground.html#lesson/dbpedia/1) runs offline.

[live-dbpedia]: https://lyxsus.github.io/ebo/playground.html#dbpedia/live.ebo

**Start with [review.ebo](review.ebo).** A reviewer wrote two papers. One of them covers both subjects of the submitted paper. How many works should the reviewer get credit for? [The Turtle fixture](review.ttl) makes the difference observable.

Try [seven standalone programs](https://lyxsus.github.io/ebo/programs.html) or the
[three-file checkout](shop/checkout.ebo). It opens a [team prelude](shop/prelude.ebo)
that re-exports a [shipping function](shop/shipping.ebo). Run
`ebo run --checked --offline --select result examples/shop/checkout.ebo`.
The total is 5150 cents. Raising the pen quantity to four reduces it to 5100.
Look up the imports in the [standard library](https://lyxsus.github.io/ebo/std.html).

For an end-to-end application see [Atlas](../integration/atlas/README.md).
Train and reload a reviewer ranker, inspect its feature evidence and step
through seven revisions without network access. The guides to
[packages](../docs/packages.md), [structures](../docs/structures.md),
[graph paths](../docs/paths.md) and [keyed tensors](../docs/keyed-features.md)
give shorter examples.

From the repository root, run the review program, verify two datasets and inspect the syntax.

```sh
cargo run --locked -- run examples/review.ebo
cargo run --locked -- run --json examples/review.ebo
cargo run --locked -- run examples/queries/witnesses.ebo
cargo run --locked -- run examples/queries/shortlist.ebo
cargo run --locked -- run examples/queries/dataset.ebo
cargo run --locked -- run --select Fellow examples/names/cycle-a.ebo
cargo run --locked -- doc examples/queries/library.ebo
cargo run --locked -- data roundtrip --check examples/data.ebo
cargo run --locked -- data roundtrip examples/data/sources.ebo | cmp - examples/data/sources.ebo
cargo run --locked -- data export --format trig examples/data/sources.ebo
uv run --locked python grammar.py examples/review.ebo --tree
uv run --locked python grammar.py --start dataset examples/data/sources.ebo
uv run --locked python -m unittest -v
```

**What works today.** [Review](review.ebo) runs end to end in Rust, including `why`. See the [M1 execution boundary](../docs/language.md#local-query-scope). All ten [data examples](#data-only-files) round-trip in Rust. The [M3 guide](../docs/modules.md) covers module loading, dataset queries, pattern algebra, grouping, edits and `whyNot`. Comments beginning with `# Expect` describe intended behavior across the wider grammar. The [M4 guide](../docs/reasoning.md) covers typed contracts, inference, validation and proof traces. The [M5 guide](../docs/solving.md) covers `reduce`, `solve`, `fixpoint` and guarded rewrites. The [M6 guide](../docs/exchange.md) covers inert expressions, immutable revisions and maintained projections. The [M7 guide](../docs/planning.md) covers physical plans and numerical contracts. The [M8 guide](../docs/neural.md) runs the frame, model, gradient and attention examples. The [M9 guide](../docs/interactive.md) covers local replay, keyed views and action receipts. The [M10 guide](../docs/checked-discovery.md) explains finite summaries, protocols and their certificates. The [M11 guide](../docs/live.md) follows a live shortlist, explanations, model inputs and actions. The [reference tests](../test_examples.py) check selected expectations independently using Python.

Each example stands alone except for explicit dependencies. Several use the same vocabulary with different facts. In particular, [data.ebo](data.ebo) gives Bo two employers to exercise validation, whereas the review fixture gives Bo just one.

## Complete programs

Each file contains its own data. Use `ebo run --checked --select result examples/programs/invoice.ebo` for a concise answer. Omit `--select result` for intermediate values and evidence. The last program uses the session host.

- [restock.ebo](programs/restock.ebo) turns stock and reservations into a purchase order, priced in cents.
- [invoice.ebo](programs/invoice.ebo) bills a bike rental with two equally priced trips and an optional credit.
- [dispatch.ebo](programs/dispatch.ebo) joins skills and coverage, then removes busy technicians.
- [outage.ebo](programs/outage.ebo) compares affected services before and after a dependency update.
- [supplier.ebo](programs/supplier.ebo) filters on a delivery date and ranks offers with a declared freight estimate.
- [calibrate.ebo](programs/calibrate.ebo) fits a sensor correction in uneven batches, exports parameters and reloads them for prediction.
- [confirm.ebo](programs/confirm.ebo) requests a quantity and confirms the available order. Start with `ebo app session start examples/programs/confirm.ebo result sample first.json` and follow the [session guide](../docs/sessions.md).

### A checkout in three files

Put these files next to one another and run `ebo run --checked --select result checkout.ebo`.

- [shipping.ebo](shop/shipping.ebo) exports the delivery function and keeps the threshold private.
- [prelude.ebo](shop/prelude.ebo) re-exports delivery and two functions from the [standard library](https://lyxsus.github.io/ebo/std.html).
- [checkout.ebo](shop/checkout.ebo) opens the prelude and prices a two-line order.

## Packages and lexical scopes
- [package.ebo](scopes/package.ebo) sets the project root and selects explicit name resolution.
- [metrics.ebo](scopes/metrics.ebo) keeps the helper that squares a value private.
- [prelude.ebo](scopes/prelude.ebo) exports a flat API and a nested API from the same declarations.
- [main.ebo](scopes/main.ebo) computes 14 through both APIs even though the caller defines its own square.
- [explicit.ebo](scopes/explicit.ebo) imports exactly three declarations to compute the sum of squares.
- [products.ebo](scopes/products.ebo) projects a record, unpacks named arguments and captures a private scale.
- [people.ebo](scopes/people.ebo) combines a static dataset with a query API. The two graph-valued bindings add no assertions.
- [facets.ebo](scopes/facets.ebo) runs the same query inside and outside its defining resource.

## Graph-bound values and binary relationships
- [team.ebo](paths/team.ebo) combines two contracts, checks a workload and proposes a new employee.
- [people.ebo](paths/people.ebo) keeps each employer paired with its own city through nested projections.
- [relations.ebo](paths/relations.ebo) defines a reusable relationship library with a recursive shape.
- [hierarchy.ebo](paths/hierarchy.ebo) applies a relationship three ways and checks a two-step path against an explicit join.
- [open.ebo](paths/open.ebo) keeps an OWL existence proof separate from a named witness.

## Graph features and keyed tensors
- [strict.ebo](features/strict.ebo) aligns observed features and an incidence matrix by RDF identity.
- [optional.ebo](features/optional.ebo) keeps observed zero and proven absence separate.
- [columns.ebo](features/columns.ebo) defines public columns with a private helper and a keyed reduction.
- [computed.ebo](features/computed.ebo) applies public functions to each researcher while retaining the driving keys.
- [resume.ebo](features/resume.ebo) suspends on one unknown cell and keeps a local projection available.

## Feature updates and gradients
- [gradients.ebo](features/gradients.ebo) sums contributions from repeated category selections into one parameter slot.
- [edits.ebo](features/edits.ebo) refreshes a local observation and recomputes its global normalization.

## Callable public interfaces
- [capabilities.ebo](scopes/capabilities.ebo) Check a function, a captured namespace and a projection against the same transform contract.

## Capabilities and numerical evidence
- [laws.ebo](scopes/laws.ebo) Check a broken codec and a wrong derivative against finite observations.
- [records.ebo](training/records.ebo) Differentiate a nested parameter record through forward, reverse and higher derivatives.

## Learning and numerical computing
- [Resumable evaluation](training/session.ebo) asks for a tensor and a label in two separate requests.
- [Deterministic relations and keyed tensors](training/keys.ebo) aligns permuted features and keeps a keyed initialization stable when Ada arrives.
- [Numerical linear algebra](training/solve.ebo) checks factor reconstruction and fits a singular system.
- [Forward and reverse differentiation](training/gradients.ebo) checks a tied gather and the adjoint identity on a weight matrix and bias.
- [Higher-order differentiation](training/higher.ebo) keeps a zero-valued adapter branch whose mixed derivative is nonzero.
- [Training and checkpointed optimizers](training/fit.ebo) checks held-out loss and byte equality after a four-step restart.
- [LoRA and quantized training](training/adapters.ebo) compares a checkpointed Int4 adapter with a floating shadow trained through a quantizer.
- [Packed affine weights](training/affine.ebo) walks through group-64 nibble order, a pullback and a low-rank update.
- [CSV prices](scopes/logs.ebo) totals integer prices.
- [Directory](scopes/directory.ebo) groups answer records and reverses a graph edit.
- [Active tasks](scopes/active.ebo) maintains counts across evidence changes.
- [Launch board](scopes/board.ebo) totals open work for each owner.
- [Closed variants](scopes/variants.ebo) checks a payload and both handlers.
- [Activation checkpointing](training/checkpoint.ebo) compares replayed and direct gradients and Hessian actions.
- [Chunked training](training/batched.ebo) computes a gradient, Hessian action and one meta-gradient on uneven batches.
- [Meta-learning controller](training/meta-controller.ebo) differentiates through adaptation on support rows and scores held-out query rows with a [bounded tape](../docs/higher.md#controller-example).
- [Online learning](training/resident.ebo) trains an adapter on three replies in a [resident evaluator](../docs/sessions.md#resident-execution).
- [A causal Transformer](training/causal.ebo) trains query and output adapters through a masked attention block.

## Binary values

- [Dense tensors](binary/tensors.ebo) compares inline binary and literal values, including unaligned views and repeated gathers.
- [E183](binary/controller.ebo) runs the two-controller skill with 32 bytes of packed state and action tables.
- [Finite lookup](binary/lookup.ebo) packs an RDF relation and keeps both witnesses on the source rows.
- [Compose gathers](binary/routes.ebo) checks repeated indices and discovers a layout for a typed table.
- [Columns and texts](binary/columns.ebo) packs a sorted column, joins and groups by position, and searches texts stored end to end.
- [Package the skill](../docs/skills.md) and replay the original 24-event demo using the [portable contract](../crates/ebo-cli/tests/fixtures/e183/skill.json).

## One story, seven stops

1. [Retrieve the evidence](review.ebo). Nine matches project to seven reviewer–work pairs. The projection hides the topic but keeps it available to an explanation.
2. [Move the projection](queries/witnesses.ebo). Requiring one shared paper gives a different answer from allowing one paper per topic.
3. [Apply the review policy](queries/shortlist.ebo). Require two distinct works, an opt-in, evidence of class membership and no author or employer conflict.
4. [Encode the reviewer features](neural/frame.ebo). This diagnostic frame includes all four reviewers **before** conflicts. The actual ranking path must filter first.
5. [Make a correction](queries/what-if.ebo). Removing the first matching topic changes a proof. Removing the second deletes a row.
6. [Update the assignment view](ui/assignment.ebo). Removing a different fact drops Bo below the threshold. Eli keeps the same key.
7. [Watch the full policy](ui/live.ebo). Keep paper counts, conflict checks, explanations and authorized model inputs in sync over six revisions.

| Reviewer | Topic witnesses | Works | Both topics on one work | Shortlist reason |
| --- | ---: | ---: | --- | --- |
| Bo | 3 | 2 | Yes | Fellow implies Researcher |
| Cy | 2 | 1 | Yes | Below two works |
| Di | 2 | 2 | No | Shares Ada's employer |
| Eli | 2 | 2 | No | Eligible |

## Data-only files

Use `data roundtrip --check` for dataset identity and `check --start dataset` for syntax.
The [data profile](../docs/data.md) preserves these messages and descriptions as inert RDF.
A successful round trip makes no claim about model execution, validation or UI behavior.

| Example | What to inspect |
| --- | --- |
| [Records and shapes](data.ebo) | Multiple classes, comma vs list, a reifier and an empty graph |
| [Identity](data/identity.ebo) | Repeated blanks, lexical integers, a directed language string and duplicate stops |
| [Sources](data/sources.ebo) | Two assertions, an unasserted claim, nested triple terms and a shared blank node |
| [Ontology](data/ontology.ebo) | Separate graphs for an ontology, shapes and staff |
| [Travel itinerary](data/itinerary.ebo) | Language tags, datetimes, nested contacts and revisiting the same station |
| [Code as data](data/program.ebo) | An inert RDF expression graph with one binder used twice |
| [Concrete vocabularies](names/defaults.ebo) | Explicit default lookup, a URN and exact concatenation |
| [Tensor frame](neural/frame.ebo) | Row keys, feature axes, model revision and gradient return route |
| [Card revisions](ui/cards.ebo) | Logical identity across snapshots and stale action handling |
| [Neural hypothesis](ui/hypotheses.ebo) | A scored suggestion cannot assert its own conclusion |

## Programs

Use the default program entry. Namespaces resolve vocabulary. Imports link code. The URL in the remote example intentionally cannot resolve.

### Names and modules

- [Overview](names/overview.ebo) imports [people](names/people.ebo) and passes an algebra as a function argument. Use `package link` to inspect it. Use `run` to evaluate `math::norm` and `math::add`.
- [Templates](names/templates.ebo) uses a computed vocabulary and a dynamic key. [Shadowing](names/shadow.ebo) distinguishes a parameter, the default IRI and a re-export.
- [Collisions](names/collisions.ebo) preserves source paths for a unique binding and exposes an ambiguity. [Instances](names/instances.ebo) distinguishes sharing a module from creating a fresh dataset.
- [Cycle A](names/cycle-a.ebo) and [cycle B](names/cycle-b.ebo) distinguish a grounded export from a strict initialization cycle.
- [Traversal](names/traversal.ebo) keeps multi-valued properties in a graph pattern. Whether qualification should support paths is open.

### Queries

- [Dataset queries](queries/dataset.ebo) shares a blank across patterns, selects named graphs and compares typed literals by RDF identity.
- [Review](review.ebo) and [expression sampler](expressions.ebo) show the surface language.
- [Library](queries/library.ebo) exports reusable patterns to [shortlist](queries/shortlist.ebo) and [witnesses](queries/witnesses.ebo) through a local module binding.
- [Library names](queries/library-names.ebo) queries the documentation of the standard library, which `reflect(std)` returns as a graph. [Program map](queries/program-map.ebo) asks which of its own functions call `replace` and have no comment.
- [Hints](queries/hints.ebo) removes Cy's type evidence. It returns four candidates with one unmet promise and three filtered matches. The command exits 1 with E004.
- [What if](queries/what-if.ebo) compares immutable graph versions. [Live](queries/live.ebo) maintains the same query across deletions and an insertion. [Recursion](queries/recursion.ebo) isolates a disconnected self-loop. [Closure](queries/closure.ebo) follows RDFS-derived edges and solves a capacity constraint.
- [Remote dependency](queries/remote.ebo) exercises offline parsing and a missing-module diagnostic.

### OWL, SHACL and types

Run these with `ebo run --json`. Add `--checked` to stop at an unmet promise or validation failure.

- [Contracts](reasoning/contracts.ebo) checks a structural type on a value, a function call and a query result. Inspect the evidence for both Bo and the employer.
- [Inference](reasoning/inference.ebo) compares RDFS and OWL views, then explains the newly matched reviewer.
- [Reports](reasoning/reports.ebo) queries a validation result as an RDF graph.
- [Scoped validation](reasoning/scoped.ebo) chooses named data, schema and policy graphs, then tests a removal.

- [Anonymous employers](reasoning/anonymous.ebo) and [aliases](reasoning/aliases.ebo) show two ways logical equivalence can lose storage behavior.
- [Existence](reasoning/existence.ebo) separates an existential promise from a named witness.
- [Qualified counts](reasoning/qualified.ebo) combines a qualified minimum with exclusive contact methods.
- [Targets](reasoning/targets.ebo) adds a validation obligation by deriving a class.
- [Variance](reasoning/variance.ebo) reverses the subtype question for validator inputs.
- [Terms](reasoning/terms.ebo) reads every triple of a graph as a record, with the kind, datatype and language of each term.

### Logic and mathematics

- [Open questions](math/open.ebo) solves for a threshold. [Reduction](math/reduction.ebo) resumes a shared partial expression.
- [Domains](math/domains.ebo) varies the meaning of a scalar equation. [Matrix](math/matrix.ebo) yields one answer, infinitely many or none.
- [Constraints](math/constraints.ebo) runs a typed equation both ways, swaps free variables and checks integer divisibility. [Search](math/search.ebo) retries an exhausted request and restricts an unsupported cubic to a finite range. Run it in inspection mode.
- [Contraction](math/contraction.ebo) changes the algebra and retains the work axis long enough to count distinct works.
- [Score](math/score.ebo) computes one number from four inputs. Compile it with `ebo device native examples/math/score.ebo ./score score`.
- [Rank](math/rank.ebo) ranks candidates in `Float32`. On a Mac, `ebo device gpu examples/math/rank.ebo rank` computes all input rows in one Metal kernel.
- [Adjoint](math/adjoint.ebo) separates transposition, adjunction and inversion.
- [Logic](math/logic.ebo) derives implication in a finite model. [Binders](math/binders.ebo) preserves a free variable. [Exchange](math/exchange.ebo) quotes a function with an explicit capture.

### Compiler questions

- [Replacement](compiler/replacement.ebo) finds an edit that distinguishes two currently valid records.
- [Observations](compiler/observations.ebo) derives state counts and linear dimensions from the operations a consumer may perform.
- [Rank](compiler/rank.ebo) needs 64 deterministic states and 42 linear coordinates. Two mixtures with identical marginals give opposite answers.
- [One policy end to end](compiler/pipeline.ebo) compares the compiled plan, edit-aware index, worker placement and ranked live view across the same graph edits.
- [Graph scoring and training](neural/device.ebo) runs a sparse contraction, checks the model and takes an authorized in-memory gradient step.
- [Repeated updates](neural/fit.ebo) trains on the same graph for three steps, binding labels to the new score receipt each time.
- [Merge weights](neural/merge.ebo) executes a discovered exact pooling rule and checks the direct calculation.
- [Distribute reads](compiler/distributed.ebo) places a checked policy across three workers. A separate [host grant](compiler/workers.json) allows local process execution.
- [Represent sets](compiler/represent.ebo) chooses a data layout from observations and edits. [Retain a decision](compiler/retain.ebo) separates two identical decisions with one change.
- [Execution](compiler/execute.ebo) runs checked trees for membership, witness counts and policy decisions. [Delivery script](compiler/delivery.json) exercises retries and rejection of stale replies.
- [Query contract](compiler/contract.ebo) checks evidence coverage, witness multiplicity, batch reads, correlated inputs and pending retries.
- [Footprint](compiler/footprint.ebo) exposes a typed, portable function for the [pinned read-only comparison](../docs/checked-discovery.md#compare-a-pinned-operation-with-transdisco).
- [Reuse](compiler/reuse.ebo) preserves the keys and changes the private witnesses. [Certainty](queries/certain.ebo) shows why projecting a witness before comparing cases matters.
- [Guarded cancellation](compiler/guarded.ebo) proves a law, applies it once, and discharges its remaining obligations in `why(answer)`.
- [Laws](compiler/laws.ebo) separates claims from evidence. [Placement](compiler/placement.ebo) executes two contraction orders. [Plans](compiler/plans.ebo) measures admissible CPU kernels against pairwise enumeration.
- [Processes](compiler/processes.ebo) tests whether measurement changes an ideal circuit. This is a future boundary case.

### Neural communication and views

- [Axes](neural/axes.ebo) repairs an input permutation. [Routing](neural/routing.ebo) merges identical feature rows and sums the returning gradients.
- [Edits](neural/edits.ebo) turns three graph revisions into count matrices. Bo’s score changes even while the answer keys stay the same. The [host test](../docs/neural.md#from-graph-edits-to-gradients) checks the resulting messages and gradients.
- [Messages](neural/messages.ebo) scores a frame with a host-supplied [model](neural/scorer.json), keys the backward pass and queries an inert proposal.
- [Backward contract](neural/backward.ebo) gives equal forward outputs and different updates.
- [Attention](neural/attention.ebo) needs one extra scalar per nonempty pool. [Stable merge](neural/stable.ebo) works with log mass.
- [Rounding](neural/rounding.ebo) exposes a precision failure when the absolute log mass is too large for binary32 to retain the difference.
- [Shared choice](neural/shared-choice.ebo) preserves a sampled function across two calls. [Top two](neural/top-two.ebo) defeats every score-only repair.
- [Live shortlist](ui/live.ebo) uses the [local ranker](ui/ranker.json) on eligible reviewers. Its [action trace](ui/live-trace.json) rechecks three stale intents and retries an approved one. [Run both views](../docs/live.md).
- [Action trace](ui/trace.json) exercises cancellation, denial, delayed responses and retries in a temporary journal. [Replay it locally](../docs/interactive.md#replay-a-local-action).
- [Review card](ui/review.ebo) rechallenges a stale selection. [Assignment](ui/assignment.ebo) combines symbolic filtering, a model invocation and keyed updates.

## Deliberate syntax failures

Each file contains one broken statement and a repair hint. Try `uv run --locked python grammar.py examples/invalid/binding.ebo`. A nonzero exit is expected.

| Broken examples | Repair |
| --- | --- |
| [Missing colon](invalid/colon.ebo), [missing separator](invalid/separator.ebo) | Restore the class colon or property separator |
| [Union in a header](invalid/class-union.ebo), [graph hole](invalid/graph-hole.ebo) | Use an expression or a pattern |
| [Binding vs constraint](invalid/binding.ebo), [chained comparison](invalid/comparison.ebo) | Use equality or two comparisons joined by conjunction |
| [Free capture](invalid/capture.ebo), [duplicate projection](invalid/outputs.ebo) | Restore scope or choose a distinct output name |

A SHACL violation, an inconsistent goal, an unavailable solver and an empty match are all legitimate things to express. Their sources belong with the positive files.

## Rules and evidence

[Rules and evidence](logic/rules.ebo) uses the review graph, derives seven
answer pairs and queries the two alternative supports for Bo and b1 as RDF.

[Six RDFS rules](logic/rdfs.ebo) and [scalar type analysis](logic/types.ebo)
are importable libraries. [Self-hosted reasoning](logic/selfhost.ebo)
demonstrates a domain-derived type, a typed expression, an error and an
unresolved cycle.

[Scalar program](logic/scalar.ebo) is a source file for the self-hosted
typechecker. Compare its inferred type with the ordinary `run` result.

[Discover shortcuts](logic/discovery.ebo) specializes predicate slots from
examples, rejects misleading aliases and replays optimized answers in the
original theory.

[The scalar compiler](logic/compiler.ebo) imports the typing theory and
emits code through rules. [Inspect instructions and wiring](logic/emit.ebo)
with ordinary Ebo queries.

[Quote an expression](logic/quotation.ebo) and reconstruct it from syntax RDF.
The [optimizer](logic/optimizer.ebo) reads resolved ports and produces reduction
and polynomial evidence. [Execute a hand-built graph](logic/rebuild.ebo) through
the checked scalar compiler.

### Transformer inference

[GPT-2](transformers/gpt2.ebo) and [Qwen3](transformers/qwen3.ebo) use the
[native CLI or Python runner](../docs/transformers.md) and local SafeTensors checkpoints. [Greedy decoding](transformers/greedy.ebo) includes a complete Ebo generation loop and needs no checkpoint.
The KV cache examples cover [GPT-2](transformers/gpt2-cached.ebo) and [Qwen3](transformers/qwen3-cached.ebo). The packed projections use [INT8 GPT-2](transformers/gpt2-int8.ebo) and [INT8 Qwen3](transformers/qwen3-int8.ebo). [Four-bit Qwen3](transformers/qwen3-affine.ebo) reads [group-64 affine](../docs/affine.md) embeddings, projections and vocabulary weights from an existing checkpoint. [Adapter feedback](transformers/adapter-feedback.ebo) reuses a frozen prefix to take a final-layer gradient step after receiving a label.
