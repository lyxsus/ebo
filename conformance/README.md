# Executable checks for the Ebo design

[Build contract](../docs/foundations.md) · [Discovery methods and proofs](../docs/discovery.md) · [Roadmap](../ROADMAP.md)

These are small reference models, counterexamples and acceptance fixtures.
They live outside the production crates. The Rust evaluator and the Python
model independently resolve and execute the first program. The comparison
runs the actual CLI in a separate working directory.

## Reproduce

From the Ebo checkout, use Python 3.12, uv and stable Rust. The optional
dependency group supplies independent RDF libraries. After installing the
locked dependencies, the fixtures use local data and need no network.

```sh
cargo build --locked
cargo build --locked -p ebo-code -p ebo-skill
uv run --locked --group binary python -m conformance.compare_binary target/debug/ebo
uv run --locked --group binary python -m conformance.compare_numerical target/debug/ebo
uv run --locked python -m conformance.compare_skill target/debug/ebo target/debug/ebo-skill-verify
uv run --locked python -m conformance.compare_packing target/debug/ebo target/debug/ebo-skill-verify
uv run --locked python -m conformance.compare_compiler target/debug/ebo target/debug/ebo-verify
uv run --locked --group conformance python -m conformance.request
uv run --locked --group conformance python -m conformance.compare_evaluator target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_datasets target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_modules target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_reasoning target/debug/ebo
uv run --locked python -m conformance.compare_solving target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_exchange target/debug/ebo
uv run --locked python -m conformance.compare_planning target/debug/ebo
uv run --locked python -m conformance.compare_neural target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_interactive target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_discovery target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_live target/debug/ebo
uv run --locked --group conformance python -m unittest discover -s conformance -p 'check_*.py' -v
cargo test --locked --workspace
```

The first Python command prints JSON for [review.ebo](../examples/review.ebo).
[request.py](request.py) recognizes definitions, static RDF names, the
positive pattern and the four calls used there. It preflights the entire
program. Only a host-supplied function can read the exact manifest key
`./review.ttl`. The demonstration fixes that reader to the local fixture.
It never interprets user paths, resolves modules or evaluates arbitrary code.

[compare_evaluator.py](compare_evaluator.py) compares the ordered key set,
selection, every full binding, every supporting triple in source atom order,
missing hints and the exit status. It requests each of seven original keys
after each of the 33 single removals with each of two profiles. This includes
requests for vanished keys. The suite also permutes all five conditions,
reverses Turtle order, renames the private slot and tests different patterns.
Seven zero-column patterns run against all 16 directed graphs on two nodes.
Their explanations expose every hidden assignment, including disconnected products.
A malformed decoy file in the working directory catches accidental reads.

The Rust [review test](../crates/ebo-runtime/tests/review.rs) also checks the
handwritten TSV and replays stale and tampered claims. The [type tests](../crates/ebo-runtime/tests/classes.rs)
enumerate all 4,096 graphs on three classes and one subject. They compare the
fixed and variable target strategies to direct enumeration of shortest paths.

The core Python grammar
suite remains independently runnable with `uv run --locked python -m unittest`.
Run the [frontend comparison](../README.md#check-the-frontend-against-the-grammar)
after changing grammar or examples.

## M21–M23 acceptance

[Numerical solvers](compare_numerical.py) compares rank, minimum-norm fits, solves and factorization invariants with NumPy on generated small matrices in two precisions.

[Binary interchange](compare_binary.py) compares native and packed storage
with the Python SafeTensors reader. [Skill replay](compare_skill.py) parses
the archive independently, checks the host maps and reconstructs E183 from
the extracted constants. [Layout discovery](compare_packing.py) tries every
field partition and every input projection for each block, decodes all
records and compares the source, standalone checker and selected dispatch
on the demo. It runs three storage and reuse policies. Only the specified
finite family of layouts is priced. None of these checks measure device speed.

## M11 acceptance

[compare_live.py](compare_live.py) varies eight facts in the review
fixture. Four give b1 and b2 the two possible topics. The other four
cover Bo's two employers, Fellow assertion and authorship of q. The
subclass profile and other assertions stay fixed. SPARQL enumerates
matching paper witnesses. Independent set operations check opt-in,
counts, employers, authorship, the selected rejection and the score.

The 256 graphs give 2,048 directed single-fact edits. Check every
transition against fresh evaluation. Of those edits, 156 change the
roster. For another 48, Bo remains admitted with a changed proof.
For 576 the roster is unchanged and Bo's rejection evidence changes.
Those include 348 that change the failure category. The four possible
completeness settings over author and employer yield 1,024 initial
decisions, including 54 unresolved decisions for Bo. A fixed eligible
reviewer keeps the overall roster open when a declaration is missing.

The comparison also checks [six displays](../examples/ui/live.ebo) and
[26 action steps](../examples/ui/live-trace.json). It checks scores, inputs,
focus, selection, grants and retry outcomes. The [CLI tests](../crates/ebo-cli/tests/ui.rs)
also check handle continuity and restoration.
The [runtime tests](../crates/ebo-runtime/tests/incremental.rs) cover
duplicate sources, alternative inference paths, changed completeness,
reordered keys, global blockers and thresholds inside joins.
The [guide](../docs/live.md) distinguishes these checks from cost probes.

## M10 acceptance

[compare_discovery.py](compare_discovery.py) reconstructs the rational
coordinate and state tables, checks graph profiles against M4 and explicit
sets, replays all query decisions against SPARQL, and checks the neural
counterexamples and held pool merges. It decodes the chosen top-two layouts
in all six receive orders and recomputes their modeled byte costs. It omits the shared-choice example's
handwritten extra coordinate. The [integration check](compare_adapter.py)
runs separately with the parent project's interpreter and pinned sources.
See [the procedure](../docs/checked-discovery.md#compare-a-pinned-operation-with-transdisco).

## M9 acceptance

[compare_interactive.py](compare_interactive.py) checks the Rust CLI against
fresh SPARQL matches and independent eligibility sets for 65 revisions.
It follows handles, focus, selection, membership and proof changes. The
[script](../examples/ui/trace.json) runs once without grants and twice with
the same permitted IDs. The check compares the full traces and verifies
both the number of commits and the resulting RDF set. [Runtime tests](../crates/ebo-runtime/tests/interactive.rs)
exercise concurrency, changed policy and stale scores. [CLI tests](../crates/ebo-cli/tests/ui.rs)
cover data inspection, authorization and inert HTML embedding.

## M8 acceptance

[compare_neural.py](compare_neural.py) is an independent Python peer. It
builds and parses binary messages, checks the two dtypes against row-wise
forward and backward equations across 72 configurations, exercises 17
refusals and compares 48 pooled results and gradients to flat softmax.
The peer sends [three graph revisions](../examples/neural/edits.ebo)
through a separate Rust process. The [embedding test](../crates/ebo-runtime/tests/modules.rs)
also checks the revision mapping, axis identity, key order and count range.
It compares plain and dictionary encodings across memory and process
boundaries with the same model, data, masks, cotangents and draws.
[Wire tests](../crates/ebo-runtime/tests/neural.rs) include signed zeros
and malformed dictionary indices. [Attention tests](../crates/ebo-runtime/tests/attention.rs)
exercise empty pools, overlaps, sender state and finite differences.
[CLI tests](../crates/ebo-cli/tests/neural.rs) exercise keyed programs
and stale approval rejection. See the [measurement scope](../docs/neural.md#numerical-and-resource-checks).

## M7 acceptance

[compare_planning.py](compare_planning.py) checks the Rust CLI against
independent Python calculations. It enumerates all 512 Boolean 1×3 and
3×2 input pairs under three observations, checks all four RDF edge
orientations, evaluates 81 weighted batches by direct triple sums, and
compares 64 Gaussian integer systems with direct inner products, pullbacks
and known preimages. [Runtime tests](../crates/ebo-runtime/tests/tensor.rs)
include bitset boundaries, wide sparse products, absent permissions,
overflow and rejected tolerances. [CLI tests](../crates/ebo-cli/tests/planning.rs)
inspect evidence, refusals and the placement crossover.

## M6 acceptance

[compare_exchange.py](compare_exchange.py) transports an inert program between
processes, verifies authority failures and checks seven journal snapshots
against fresh SPARQL queries, reviewer counts and expected SHACL targets.
The two alias histories agree before removal and differ afterward.
[Runtime tests](../crates/ebo-runtime/tests/incremental.rs) compare every
ground support after 128 edits each in RDFS and OWL. [Store tests](../crates/ebo-runtime/tests/store.rs)
exercise conflicting writers, scopes, corruption and named edits. A separate
[process interruption test](../crates/ebo-runtime/src/store.rs) exits between
file sync and publication and then reopens the directory.

## M5 acceptance

[compare_solving.py](compare_solving.py) uses only Python's standard library
and the Rust CLI. Its independent calculations use exact fractions, small
determinants, greatest common divisors and finite sets. The checks exercise
the [documented fragment](../docs/solving.md).

- Resume 63 calculations and check that each evaluates the shared product
  once. Check 25 guarded cancellations and the counterexample for each
  unguarded version.
- Compare 540 integer intervals with direct enumeration. Compare 525
  correlated searches with all 25,725 candidate pairs.
- Check integer divisibility and primitive basis steps on 441 equations.
  A basis whose step skipped every other solution would fail this test.
  Check 1,024 additional two-equation systems in three integer slots using
  the greatest common divisor of the rank-two minors before and after
  adding the target column. Expect 657 integer lines and 367 contradictions.
- Enumerate all subsets on each of 512 directed three-node graphs. Check
  all 712 fixed points, each least solution by set intersection, and the
  edges cited for each new node.
- Independently determine the ranks of 7,290 rational systems and their
  augmented matrices by minors. Replay the elementary row operations.
  Check 450 unique assignments, 6,052 complete affine families and 788
  contradictions. Check basis dimension, independence, the origin and
  every kernel direction.

These are bounded checks. [Runtime tests](../crates/ebo-runtime/tests/solving.rs)
also cover altered certificates, unsupported and undefined goals, exhaustion,
checked output and guard failures. [CLI tests](../crates/ebo-cli/tests/solving.rs)
run the published sources from another directory.

## M4 acceptance

[compare_reasoning.py](compare_reasoning.py) invokes the Rust binary in
another working directory. The Python libraries are test oracles only.
Read the [supported profiles](../docs/reasoning.md) before interpreting
the results.

- Compare 12 validation decisions on five examples against pySHACL,
  including raw, materialized and edited graphs. Also check the two
  [inline evidence examples](../examples/reasoning/contracts.ebo) against
  the independent parser, source ranges and rule closures.
- Toggle seven schema assertions on 128 Turtle inputs. Compare five
  relations on the declared individuals and classes under each of two
  profiles against RDFLib with OWL-RL. For each nonempty projection ask
  `why` for one selected key. Replay the 816 traces in premise order.
  Check asserted facts against the original graph. Test each derived fact
  against a fresh closure of just its cited premises. This checks sufficiency,
  leaving proof minimality and completeness outside the comparison.
- Toggle seven groups of data facts on 128 inputs. Compare the multiset of
  752 top-level SHACL findings with pySHACL using focus, component, path,
  value, source shape and severity. The comparison abstracts blank labels.
  [Rust tests](../crates/ebo-runtime/tests/reasoning.rs) also query the
  report graph and verify complex path structure, shape errors, alias
  handling, disjoint counts, datatype checks and contradictory views.
- Run 128 further combinations through a library that loads its own schema
  and policy. Join each input graph to that schema, materialize OWL,
  check every typed employee and validate through an imported function.
  Compare all projected keys and 168 findings including a qualified count
  over a two-step path that uses a transitive property.

[CLI tests](../crates/ebo-cli/tests/reasoning.rs) check inspection and
checked publication separately. [LSP tests](../crates/ebo-cli/tests/lsp.rs)
cover graph opt-in, document edits, proof links and diagnostics.

## M3 acceptance

[compare_modules.py](compare_modules.py) sends real modules and queries through
the Rust binary from another working directory. Each of 64 directed import
graphs has 27 assignments of zero or one local term to each of three modules.
The same [synchronous propagation model](../test_namespaces.py) supplies all
three expected export sets. The 1,728 first-module results split into 224
missing, 1,024 unique and 480 ambiguous. The [Rust linker tests](../crates/ebo-modules/tests/link.rs)
also compare against reachability and count the strongly connected subset.

For one reviewer and three possible papers, enumerate the nine independent
authorship and topic facts. Compare both forms of projection and every
ordered witness pair with the direct sets. Of 512 inputs, 307 match neither
query, 169 match both, and 36 permit separate papers only. This exhausts
this finite fixture. It provides no completeness guarantee for arbitrary
query plans.

A further 1,024 variants run the [shortlist policy](../examples/queries/shortlist.ebo).
Vary eight facts independently under all four combinations of author and
employer completeness. Compare the keys and first recorded cause to direct
Boolean conditions. Expected counts are 768 missing positive, 128 below the
threshold, 100 excluded, 21 unresolved and 7 present.

The [module CLI tests](../crates/ebo-cli/tests/modules.rs) exercise link,
documentation, offline remote pins, source-relative execution, cycles,
occurrence evidence, incomplete inputs and policy explanations. Network
transport is replaced by a controlled fetch in the [host tests](../crates/ebo-cli/src/host.rs).
No conformance check contacts a remote module.

## M2 acceptance

[compare_datasets.py](compare_datasets.py) runs the CLI from a temporary working
directory and compares each [data example](../examples/README.md#data-only-files)
with a [handwritten TriG fixture](data/). The fixtures use Turtle collection
and property-list syntax and different blank labels. The test compares
the actual output bytes of `roundtrip`, reloads fresh Ebo, requires a stable
second export, and tries all four standard formats for both RDF versions.

- PyOxigraph parses the TriG expectations and the output for all supported
  cases. The suite canonicalizes in-memory quad sets with literal spelling
  intact. It avoids a store that could normalize the two integer badges.
- A second pass adds a sentinel triple to every explicit graph block in both
  TriG documents. Ordinary quad equality misses a removed empty graph. The
  sentinel comparison must catch deletion of `pending`. The header matcher
  is specific to these fixtures and writer output.
- RDFLib independently parses the RDF 1.1 subset with literal normalization
  disabled. Each quad becomes a fresh node with four labeled arcs, so the
  comparison requires one blank-node renaming across all graphs.
- A refused export must return status 1, diagnostic `D004` and empty stdout.

The current ten fixtures contain 229 graph/triple pairs. The 80 export cases
include 47 matching outputs and 33 expected refusals. Six RDF 1.1 datasets
also pass through RDFLib. The [Rust tests](../crates/ebo-data/tests/) check
nested quotes, blank graph names, cycles, exact literal terms and global
isomorphism separately.

## M1 acceptance

[review.tsv](review.tsv) is a hand-written expectation, one full witness
per row. Expand local names with `https://example.org/review/`. The type
path starts at the asserted class and lists each step up to Researcher.
Compare distinct ordered pairs for membership and triples for explanations.

| Input change | Keys | Full witnesses | Bo and b1 |
| --- | ---: | ---: | --- |
| Original, subclass profile | 7 | 9 | graphs and logic via Fellow |
| Remove b1 logic | 7 | 8 | graphs via Fellow |
| Then remove b1 graphs | 6 | 7 | absent |
| Original, asserted profile | 5 | 6 | absent |

- [Frontend shape](tests/structure.rs) checks the actual Rust tree, Unicode
  source spans, ordered slots, qualified predicates, class headers and hints.
- [RDF ingestion](tests/ingress.rs) checks 33 distinct ground triples, duplicate
  events, blank labels across loads, relative IRIs and a malformed suffix.
  [identity.ttl](identity.ttl) gives three occurrences, two RDF terms and one
  numeric value. The pinned `oxttl` reader retains both terms. PyOxigraph
  0.5.14 parses both but its store retains a single triple on this fixture.
  Recheck that behavior on upgrades. Keep the SPARQL comparison IRI-only.
- [Preflight](check_request.py) mutates names, hints, argument labels, graph
  sources, the selected row and the profile. Unknown calls, strict cycles
  and ill-formed requests must fail before the reader runs.
- [Reference matcher](model.py) uses indexed joins, forward class propagation
  and proof replay against raw occurrences. [Review checks](check_review.py)
  compare every single occurrence removal under both profiles with a distinct
  SPARQL property-path query. They also reject forged, malformed and stale
  witness proofs. This comparison uses a separate query engine. The Turtle
  readers in PyOxigraph and `oxttl` share the Oxigraph implementation family.
  [RDFLib](check_views.py) supplies another parser for the fixture.
- [Binding](check_binding.py) instantiates pattern literals from the library
  and connects their public slots in the host. It checks fresh private slots,
  projection order, capture and certainty across two snapshots.
- [Plans](check_plans.py) compare 4,096 small type graphs to reverse traversal
  and verify all three target class extensions per graph. Path and closure
  checks use the trusted input snapshot. The separate general join matcher
  remains the comparison for completeness of whole queries.

## Work counts

The units below are records or visits. They exclude index construction,
allocation costs, CPU time, data transfer and device execution.

| Case | Reference | Alternative |
| --- | --- | --- |
| 128 classes in one chain, one subject per class | 8,256 memberships in the full closure | 128 members and 127 successor links for the last class |
| 128 reviewers, distinct works and topics | 49,408 candidate row visits in source order | 640 using smallest indexed buckets, 5 for one bound key |
| Disconnected output and two intersecting filters | 16,768 visits using greedy bucket size | 258 visits by intersecting before combining |
| One work with 1,024 authors and 1,024 topics | 1,048,576 logical assignments | 1,024 keys and one shared set of 1,024 topics |

[Factorization](check_factorization.py) checks the recognized two-leaf pattern
on every permutation of the review atoms, every individual removal in both
profiles and all 256 two-by-two edge sets. It refuses an extra edge connecting
the leaves. The large product count is computed from factor sizes.

## Beyond M1

| Check | What it exercises |
| --- | --- |
| [Wiring](check_wiring.py) | Search all 15 partitions, check 225 directional containments and generate distinguishing RDF graphs |
| [Graph views](check_views.py) | Extract static Ebo graph bodies and unions from five examples. Run RDFLib, OWL-RL and pySHACL with explicit materialization choices |
| [Contracts](check_contracts.py) | Check weakest precondition composition on 16,384 cases, shared choice and all 343 three-world action tables |
| [Knowledge](check_knowledge.py) | Derive a bounded decision tree for Boolean membership, enforce allowed reads and replay every input |
| [Observations](check_observations.py) | Parse the keys and bounded count consumer, derive [exact summaries](affine.py), check update maps, lower bounds and distinguishing edits |
| [Lineage](check_lineage.py) | Derive [symbolic supports](lineage.py) and exact dimension counts. Compare with explicit ranks on three bits and full graph recomputation under up to three deletions |
| [Attention](check_attention.py) | Discover a rational decoder in a chosen feature family, verify a polynomial identity, test disjoint pools, backward behavior and rounding |
| [Operations](check_probes.py) | Compare a probe's information content to what the arithmetic search can express within its budget |
| [Composition](check_composition.py) | Recover additive coordinates, distinguish one-sided from two-sided contexts and fit joint merge laws for attention and an ordered recurrence |
| [Encoding](check_encoding.py) | Evaluate all labeled four-state monoids with identity zero and 24 two-bit codes per table |
| [Variance](check_variance.py) | Fit a bilinear merge, then extract additive statistics with a nonlinear decoder |

Only the stated fragments are exercised. The tests do not establish general
OWL or SHACL conformance, universal optimization, a GPU speedup, a neural
training result or a persistent database. The exact linear bounds require the
domains and edit policies in [the derivation](../docs/discovery.md).

## M12 acceptance

[The execution comparison](compare_execution.py) uses SPARQL, the M11
decision oracle, a prefix check and exact rational arithmetic. Replay all
three query plans, then compare 72 two-pool reductions.

```sh
uv run --locked --group conformance python -m conformance.compare_execution target/release/ebo
```

## M13 acceptance

[The layout comparison](compare_representation.py) checks all final
point assignments, decodes the five physical layouts and compares
snapshot and mutable reviewer records with the M11 oracle.

```sh
uv run --locked --group conformance python -m conformance.compare_representation target/release/ebo
```

## M14 acceptance

[The deployment comparison](compare_distributed.py) enumerates legal
holders and all owners per batch. It checks the objective independently,
replays receive orders and restarts the actual local process coordinator.

```sh
uv run --locked --group conformance python -m conformance.compare_distributed target/release/ebo
```

## M15 acceptance

The [device comparison](compare_device.py) checks 37 input and model
combinations, a three-step fit, six replay frames and three worker
runs of the [integrated example](../examples/compiler/pipeline.ebo).
The oracle intersects named sets of works and differentiates the
pointwise model in Python. The portable run uses CPU. Add
`--device metal` to the command below to require actual hardware,
including the scoring batches behind the live view. See the
[device guide](../docs/accelerator.md) for bounds and failure modes.

```sh
uv run --locked --group conformance python -m conformance.compare_device target/release/ebo
```

## Numerical computing

After `cargo build --locked -p ebo-cli`, check the CPU solvers against
NumPy and compare both derivative directions against PyTorch. See
[the solver guide](../docs/numerical.md) and [AD contract](../docs/autodiff.md).

```sh
uv run --locked --group binary python -m conformance.compare_numerical target/debug/ebo
uv run --locked --group inference python -m conformance.compare_autodiff target/debug/ebo
```

[Higher derivatives](../docs/higher.md) add an independent check through three unrolled updates.

```sh
uv run --locked --group inference python -m conformance.compare_higher target/debug/ebo
```

[Training](../docs/training.md) compares each step of Float32 and Float64 SGD and AdamW on CPU.

```sh
uv run --locked --group inference python -m conformance.compare_training target/debug/ebo
```

[Adapters](../docs/adapters.md) exercise actual integer storage, two surrogate policies and a causal model.

```sh
uv run --locked --group inference python -m conformance.compare_adapters target/debug/ebo
uv run --locked --group inference python -m conformance.compare_causal_training target/debug/ebo
```
