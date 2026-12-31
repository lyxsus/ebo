# Executable checks for the Ebo design

[Build contract](../docs/foundations.md) · [Discovery methods and proofs](../docs/discovery.md) · [Roadmap](../ROADMAP.md)

These are small reference models, counterexamples and acceptance fixtures.
They live outside the production crates. The Rust evaluator and the Python
model independently resolve and execute the first program. The comparison
runs the actual CLI in a separate working directory.

## Finite contracts

Run `sh conformance/finite/check.sh` with Ebo, jq and rustc. Set `EBO_BIN` to select
a local build. The driver stages the existing review Turtle fixture in a
temporary directory and passes the source of `examples/review.ebo` to the
[pattern reader](finite/review.ebo). The checks use the Ebo parser and RDF
reader. They independently implement [ground joins](finite/joins.ebo),
[reverse membership](finite/membership.ebo) and [exact indicator arithmetic](finite/polynomial.ebo).
The Python reference matcher and SPARQL comparisons below remain separate.

## Reproduce

From the Ebo checkout, use Python 3.12, uv, jq, timeout and stable Rust. The optional
dependency groups supply independent RDF libraries and the PyTorch and
Transformers references used by Python test discovery. After installing the
locked dependencies, the fixtures use local data and need no network.

```sh
cargo build --locked
cargo build --locked -p ebo-cli --bins
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo binary
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo numerical
sh conformance/process/skill.sh target/debug/ebo target/debug/ebo-skill-verify
sh conformance/process/compiler.sh target/debug/ebo target/debug/ebo-verify
uv run --locked --group conformance python -m conformance.request
uv run --locked --group conformance python -m conformance.compare_evaluator target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_datasets target/debug/ebo
sh conformance/process/modules.sh target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_reasoning target/debug/ebo
uv run --locked python -m conformance.compare_solving target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_exchange target/debug/ebo
sh conformance/process/planning.sh target/debug/ebo
uv run --locked python -m conformance.compare_neural target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_interactive target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_discovery target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_live target/debug/ebo
EBO_BIN=target/debug/ebo sh conformance/finite/check.sh
uv run --locked --group conformance --group parity python -m unittest discover -s conformance -p 'check_*.py' -v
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
Run the [frontend comparison](../CONTRIBUTING.md#check-the-frontend-against-the-grammar)
after changing grammar or examples.

## Atlas and explicit modules

```sh
cargo build --locked -p ebo-cli --bin ebo
cargo test --locked -p ebo-cli --test atlas --test packages --test scopes --test paths --test features
cargo test --locked -p ebo-runtime --test facets --test relations
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo atlas
```

[Atlas](../integration/atlas/README.md) is a local locked project.
[The independent oracle](oracle/workloads/atlas.ebo) implements the review policy,
SiLU derivative and SGD in scalar Ebo. It compares 69 numerical values
at absolute tolerance 1e-12 and checks seven sets of keys, witnesses,
masks, winners and the direct versus optimized timeline. Starting with
an empty package cache, it also groups the three possible workloads by
each available reply and verifies the least informative sufficient one
for three goals. Each reply is replayed. The CLI tests also verify
authorization, named checkpoint state, export and cold consumption.
The [shared syntax cases](../scope-cases.tsv) exercise both parsers.
[The finite closure oracle](../crates/ebo-runtime/tests/relations.rs)
covers every three-node directed graph and every one-edge update.

## M21–M23 acceptance

[Numerical solvers](oracle/README.md) compares rank, minimum-norm fits, solves and factorization invariants against frozen NumPy results on generated small matrices in two precisions.

[Binary interchange](oracle/README.md) compares native and packed storage
with a SafeTensors 0.8.0 reference file. [Skill replay](finite/skill.ebo) parses
the archive independently, checks the host maps and reconstructs E183 from
the extracted constants. [Layout discovery](finite/packing.ebo) tries every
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
handwritten extra coordinate. The [integration check](process/adapter.sh)
replays 52 pinned G30 outputs without importing the parent project.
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

[The planning comparison](process/planning.sh) checks the Rust CLI against
independent [scalar calculations](finite/planning.ebo). It enumerates all 512 Boolean 1×3 and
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

[The module check](process/modules.sh) sends real modules and queries through
the Rust binary from another working directory. Each of 64 directed import
graphs has 27 assignments of zero or one local term to each of three modules.
The same [synchronous propagation model](finite/modules.ebo) supplies all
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
the actual output bytes of `data roundtrip`, reloads fresh Ebo, requires a stable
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

The eleven fixtures, including a package manifest, contain 258 graph/triple
pairs. The 88 export cases include 55 matching outputs and 33 expected
refusals. Seven RDF 1.1 datasets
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
- [Plans](finite/plans.ebo) compare 4,096 small type graphs to reverse traversal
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

[Factorization](finite/factors.ebo) checks the recognized two-leaf pattern
on every permutation of the review atoms, every individual removal in both
profiles and all 256 two-by-two edge sets. It refuses an extra edge connecting
the leaves. The large product count is computed from factor sizes.

## Beyond M1

| Check | What it exercises |
| --- | --- |
| [Wiring](finite/wiring.ebo) | Search all 15 partitions, check 225 directional containments and generate distinguishing RDF graphs |
| [Graph views](check_views.py) | Extract static Ebo graph bodies and unions from five examples. Run RDFLib, OWL-RL and pySHACL with explicit materialization choices |
| [View contracts](finite/views.ebo) | Check five observers, prediction fallback and freshness over all 65 assertion histories |
| [Contracts](finite/contracts.ebo) | Check weakest precondition composition on 16,384 cases, shared choice and all 343 three-world action tables |
| [Knowledge](finite/knowledge.ebo) | Derive a bounded decision tree for Boolean membership, enforce allowed reads and replay every input |
| [Observations](check_observations.py) | Parse the keys and bounded count consumer, derive [exact summaries](affine.py), check update maps, lower bounds and distinguishing edits |
| [Lineage](finite/lineage.ebo) | Derive symbolic supports and exact dimension counts. Compare with explicit ranks on three bits and full graph recomputation under up to three deletions |
| [Attention](finite/attention.ebo) | Discover a rational decoder in a chosen feature family, verify a polynomial identity, test disjoint pools, backward behavior and rounding |
| [Operations](finite/probes.ebo) | Compare a probe's information content to what the arithmetic search can express within its budget |
| [Composition](finite/composition.ebo) | Recover additive coordinates, distinguish one-sided from two-sided contexts and fit [joint merge laws](finite/merge.ebo) for attention and an ordered recurrence |
| [Encoding](finite/encoding.ebo) | Evaluate all labeled four-state monoids with identity zero and 24 two-bit codes per table |
| [Variance](finite/variance.ebo) | Fit a bilinear merge, then extract additive statistics with a nonlinear decoder |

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

[The layout comparison](process/representation.sh) checks all final
point assignments, decodes the five physical layouts and compares
snapshot and mutable reviewer records with the pinned M11 answers.

```sh
sh conformance/process/representation.sh target/release/ebo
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
[NumPy values](oracle/README.md) and both derivative directions against frozen PyTorch results. See
[the solver guide](../docs/numerical.md) and [AD contract](../docs/autodiff.md).

```sh
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo numerical
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo autodiff
```

[Higher derivatives](../docs/higher.md) add an independent check through three unrolled updates.

```sh
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo higher
```

[Training](../docs/training.md) compares each step of Float32 and Float64 SGD and AdamW on CPU.

```sh
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo training
```

[Adapters](../docs/adapters.md) exercise actual integer storage, two surrogate policies and a causal model.

```sh
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo adapters
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo causal_training
```

## Packed weights, chunked differentiation and resident execution

Build the release CLI and run the CPU checks from the Ebo root. These checks
use generated tensors, temporary projects, and independent reference code.
The Ebo executable has no Python, PyTorch or MLX runtime dependency.

```sh
cargo build --locked --release -p ebo-cli
bin=target/release/ebo
uv run --locked --group binary --group inference python -m conformance.compare_affine "$bin"
uv run --locked --group binary --group inference python -m conformance.compare_affine_decoder "$bin"
uv run --locked --group binary --group inference python -m conformance.compare_resident_decoder "$bin"
uv run --locked --group binary --group inference python -m conformance.compare_batch "$bin" --sweep
uv run --locked --group binary --group inference python -m conformance.compare_batch "$bin" --limits
uv run --locked --group binary --group inference python -m conformance.compare_batch "$bin" --restart
uv run --locked --group binary --group inference python -m conformance.compare_batch "$bin" --groups 8192 --chunk 64
uv run --locked --group binary --group inference python -m conformance.compare_resident "$bin"
```

On macOS append `--device metal` to run the corresponding GPU checks.
Use `cargo test --locked -p ebo-cli --test affine --test batch --test resident -- --ignored --test-threads=1` for the live device tests. The
[packed projection](../docs/affine.md), [chunked mean](../docs/higher.md#chunked-means-and-second-derivatives)
and [observation protocol](../docs/sessions.md#resident-execution)
are separate contracts. The fixtures exercise them both separately and together.

| Check | Comparison |
| --- | --- |
| `compare_affine` | Float32 forward, input and low-rank pullbacks against a PyTorch matrix built from the original 4-bit codes. Three metadata dtypes. An uneven chunked loss checks the gain and both adapters through forward-over-reverse and reverse-over-reverse. |
| `compare_affine_decoder` | Two synthetic Qwen3 layers, GQA, full versus chunked prefill, cached next tokens and fused PyTorch attention. Also rejects conflicting quantization metadata. |
| `compare_resident_decoder` | Two token observations and a label. Compare eight selected scores, a last-block query/value adapter update and the new scores. Check that the frozen prefix is reused after feedback and a fresh trajectory requires zero new packed uploads. |
| `compare_batch` | One nested meta-gradient and a coupled Adam update versus one full PyTorch graph. The controller has 2 states, 8 records, 14 features, width 32, 28 hypotheses and 4 masks per group. The support split holds two out of every three groups. |
| `compare_resident` | Drive three typed online LoRA updates. Compare CPU checkpoint objects against the cold protocol at all four boundaries, restore each prefix, and verify the final result. Report separate first, warm and cold trajectory times. |

The [controller](../examples/training/meta-controller.ebo) is an ordinary
Ebo import. `--sweep` covers four learning-rate/decay combinations.
`--restart` compares five consecutive steps against a fresh process
continuing a checkpoint saved after step two. It checks the entire
optimizer checkpoint and the number of chunks actually executed.
`--limits` checks
one shared unchunked value-and-gradient and a chunk size of 64. It expects
the 1,152-group unchunked control to hit the tape guard. A larger fixed
archive than the per-array guard is exercised with 8,192 groups. The
script reports high-water resident memory for the Ebo child with `wait4`
on macOS and Linux. It excludes the Python process. This measurement
does not determine accelerator memory. The logical trace high-water
mark counts live AD cells across the nested arenas. A separate metric sums
Metal's reported allocation sizes for simultaneous temporary matrix buffers
and retains the largest such sum. The tests require both this peak and the
trace peak to stay fixed across the three chunked cases in `--limits`.

### Optional local comparisons

Point `PY` at an environment with PyTorch, NumPy, SafeTensors, MLX and
MLX-LM. `QWEN4` must be an already downloaded local MLX Qwen3-4B-4bit
snapshot. The full model probe verifies the SafeTensors digest before
running either decoder. The numerical oracle uses Float32 computation.
No prompt is sent to an external service.

```sh
export HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 OMP_NUM_THREADS=1
bin=target/release/ebo
"$PY" -m conformance.compare_affine "$bin" --mlx
"$PY" -m conformance.compare_affine_decoder "$bin" --device both --mlx "$QWEN4" \
    --sha256 e240c0bdc0ebb0681bf0da0f98d9719fd6ebe269a3633f81542c13e81345651d \
    --prefill-chunk 4 --prompt 'The capital of France is Paris. The capital of Germany is'
```

The following additional checks require the local TransDisco workspace,
its environment, verified APM320 run directories and the previously
pinned model files. Set `APPRENTICE_SOURCE` to an exported directory containing `ranking.ebo` and `read.ebo`. Set `Q_ADAPTER` to the matching trained Qwen3 run
directory and `ARCHIVE_ROOT` to the parent of the four runs. The scripts
read immutable weights and create disposable test inputs. No evaluation
uses the original research task outcomes or runs a training experiment.

```sh
export PYTHONPATH=.. HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 OMP_NUM_THREADS=1
bin=target/release/ebo
"$PY" -m conformance.compare_affine "$bin" --device metal --archives \
    "$ARCHIVE_ROOT"/20261221T125052Z-19a4d8 "$ARCHIVE_ROOT"/20261221T125442Z-79adf6 \
    "$ARCHIVE_ROOT"/20261221T130903Z-89f181 "$ARCHIVE_ROOT"/20261221T131825Z-010b37
"$PY" -m conformance.compare_batch "$bin" --manual-hvp --sweep
"$PY" -m conformance.compare_backbones "$bin" --device both
"$PY" -m conformance.compare_resident_decoder "$bin" --device both --mlx "$QWEN4" --adapter "$Q_ADAPTER"
"$PY" -m conformance.compare_resident "$bin" --apprentice "$APPRENTICE_SOURCE" --trials 9
```

`--manual-hvp` checks the same seeded weights and 576 groups against
a fixed CPU control that uses Apprentice’s earlier chain rule. It combines
separately computed chunk gradients and Hessian-vector products. The
control asserts zero runtime-managed chunks. The script compares
the two Adam moments, resolved parameters, post-update probabilities and
argmaxes. Append `--device metal` to compare the accelerated path against
the original CPU implementation.

To compare against Apprentice's original tiled CPU bridge, use the same
`compare_affine` archive command with `--device cpu --bridge` in place of
`--device metal`. The fixed CPU control unpacks nibbles on the host,
expands balanced dense tiles in Ebo and checks that it performed zero
packed products. Both paths use the supplied binary. Neither control
depends on the current Apprentice training or projection implementation.

`compare_backbones` reads original full archives and selects the last
attention layer with both query and value projections. `compare_affine`
also uses the archived low-rank factors. These tests use two synthetic
activation rows per projection. Only Qwen3 has a complete decoder check
in this suite. Isolated projections cannot establish full-model parity
for the hybrid architectures.

`compare_resident_decoder` reads a pinned Qwen3-4B snapshot and the
corresponding last-layer rank-8 query/value adapter. The two prefixes
are “Choose a letter:” and “Choose another letter:”. The label is index
1 among A through H. Ebo differentiates cross-entropy and applies one SGD
step at 1e−5. The MLX reference uses the ordinary model forward for all
score checks. Its short-sequence attention path does not expose the
intermediate needed for a pullback on this build. For that gradient the
reference uses ordinary MLX array operations to compute attention in the
final block. It checks this expansion against the ordinary model before
and after updating. The other 35 layers are fixed throughout.

### Observed boundaries on the development Mac

- Across six packing comparisons with MLX 0.32.5 (three floating dtypes
  on CPU and Metal), all 49,152 words and their group metadata matched
  under the corresponding explicit tie policy. The eight archived
  projections on each backend had maximum absolute errors below 1.1e−5
  for outputs and input derivatives, and below 7.7e−5 for adapter gradients.
  Against the original tiled CPU bridge on those same inputs, all eight
  native CPU projections had identical outputs and B gradients. Differences
  in the input and A gradients reached 1.05e−5 and 6.11e−5 respectively.
  Comparing native Metal against the same tiled CPU bridge, all eight
  projections passed. The largest errors for output, input gradient,
  A gradient and B gradient were below 1.91e−6, 1.05e−5, 6.68e−5 and
  2.68e−5 respectively.
- The 36-layer Qwen3 decoder at revision
  `4dcb3d101c2a062e5c1d4bb173588c54ea6c4d25` produced `[19846,13]`
  for the longer prompt above. All 12 prefill argmaxes matched the
  independent full pass. The largest difference over 1,823,232 logits
  per device was below 1.8e−4.
- The separate three-observation test selected G, E and E for the base,
  adapted and updated predictions. Across both devices, all 24 scores
  per device were within 4.6e−5 of the reference. All 81,920 gradients
  were within 5.7e−5 and all 81,920 updated parameter values were within
  3.8e−9. The live tape peaked at 2,950,205 cells. The Metal worker held
  253 handles and uploaded 252 projection weights on the first trajectory
  and zero on the second. The embedding readout uses a CPU gather. These
  are synthetic prompts and a specific adapter. The two checks took
  15.233 s and 15.714 s for a first Metal trajectory, then 1.815 s and
  1.600 s for the second. These timings include the three requests through
  the final response. The two pairs illustrate cache use and do not
  estimate sustained throughput.
- At 576 groups the unchunked controller reached 13,747,321 tape cells
  and 1,132,304 bytes of temporary Metal buffers in the largest dispatch.
  The unchunked 1,152-group control hit N003. With 64-group chunks the
  peaks were 1,935,127 cells and 198,416 bytes in the 576, 1,152, 2,304
  and 8,192 group cases. At 8,192 groups both backends agreed with PyTorch
  on 16,384 of 16,384 decisions. The fixed inputs still grow. After five
  steps on 576 groups, the restarted and uninterrupted optimizer bytes
  agreed on each backend. The restored process executed 45 of 75 chunks.
  In `--sweep --manual-hvp`, the new controller matched all 1,152 decisions
  in each of four settings on both backends. The largest probability
  difference from the original Ebo HVP code was below 9.6e−7.
- In the four-case sweep, small moment differences
  close to Adam's epsilon amplified into an update discrepancy up to
  0.00144 with zero decay. The check validates both moments and the
  optimizer formula on every entry, compares parameters directly when
  the reference first moment exceeds 1e−7 in magnitude, and compares
  probabilities and argmaxes for the full post-update model. With the
  same Ebo gradient fed to PyTorch Adam, all 513 parameters were within
  3e−8 on both backends across the four cases. Long training
  trajectories can still diverge.
- Warm timings exclude startup and write one final checkpoint. The cold
  path launches a process for each request and persists intermediate
  checkpoints. Compare these as end-to-end host workflows. They cannot
  isolate kernel speed or establish a general speedup.
