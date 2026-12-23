# Ebo implementation roadmap

**M1 through M60 have bounded Rust implementations.** [Reduce and solve](docs/solving.md) with `cargo run --locked -- run examples/math/constraints.ebo`. See [types and reasoning](docs/reasoning.md) for checked execution and validation. Run the [shortlist](examples/queries/shortlist.ebo) with `cargo run --locked -- run examples/queries/shortlist.ebo`. Read the [module guide](docs/modules.md) for the supported fragment. Verify [data.ebo](examples/data.ebo) with `cargo run --locked -- roundtrip --check examples/data.ebo` or print TriG with `cargo run --locked -- export --format trig examples/data.ebo`.

From the checkout, use `cargo run --locked -- run examples/review.ebo` to load [review.ttl](examples/review.ttl), see seven typed rows and inspect why Bo and b1 matched. Add `--json` after `run` for [reference comparison](conformance/README.md).

This is a proposed delivery order. Milestone numbers describe dependencies, not dates or released versions. The repository owns executable examples and acceptance tests. The language hub holds design discussion and unresolved choices. TransDisco owns the separate research protocols, measurements and scientific conclusions.

[Example guide](examples/README.md) · [Current grammar](ebo.lark) · [Syntax checks](test_grammar.py) · [Fixture checks](test_examples.py)

## Native applications

See [runnable applications](integration/general/README.md). M1 through M30 are listed under [where we are](#where-we-are) and M49 onward in the two sections after this table. Each entry describes the current scope of its milestone.

| Milestone | Available | Still open |
| --- | --- | --- |
| M31 | [Affine four-bit weights](docs/affine.md) in groups of 32 or 64 on CPU and Metal | Other group sizes and bit widths, packed kernels on other devices and arbitrary model families |
| M32 | [Local sharded SafeTensors](docs/affine.md#m32--local-sharded-models) linked as one file-backed namespace with verified shards | Package locks and remote acquisition do not expand a shard index |
| M33 | [Branching investigation](integration/investigation/README.md) with forked KV and recurrent state, compared with recomputation | CPU only, one linked program per tree, and no cache survives the invocation |
| M34 | [Larger numerical arrays](integration/investigation/README.md#m34--larger-activations) by opt-in and right-aligned rectangular causal attention | At most 16,777,216 cells per array, for `run` and `branch` only. Tape and matrix work budgets stay separate |
| M35 | [Activation replay](docs/higher.md#m35--activation-replay) for first-order derivatives of a pure unary tensor function | Nested derivatives and `batchMean` use the ordinary tape. Records and several active inputs need an ordinary call |
| M36 | [Local evidence selection](integration/investigation/README.md#m36--local-evidence-selection) over PDF, text and HTML with native chat tokenizers | PDFs need a text layer. The recorded development question still gets a wrong answer |
| M37 | Closed variant dispatch, explicit scalar generic arguments, conditional self-tail calls and checked calls | Named calls and complex generic relationships need explicit type arguments. M44 adds opt-in inference and M55 adds mutual tail jumps |
| M38 | Embedded Ebo source libraries, text, regex, math, paths, CSV, JSON with exact numbers and null, and JSONL | Wider OS support. A fraction that the host passes to a function must arrive as JSON text |
| M39 | Transitive effect reports, ordered task groups, cancellation and single-use file handles | Static ownership proofs beyond the staged readers of M46, and preemption inside native calls |
| M40 | Register plans, branch and closure bytecode, evaluator parity, traces and slot allocation metrics | Specialized kernels still delegate and native heap allocations are outside the counters |
| M41 | Durable transactions across named stores, subscriptions, loopback service and versioned C ABI | Cross-directory coordination and remote subscriptions |
| M42 | Starter, portable bundles, REPL, benchmarks, list shrinking, VM coverage and debugger, rename preparation and native installers | Native kernel debugging and automatic platform release publication |
| M43 |[Directory](examples/scopes/directory.ebo), grouped and indexed answer records, scalar keys, reversible default-graph snapshots, persistent maps, nested comprehensions and compact patches | Finite generators and default graphs only |
| M44 |[Funds](integration/platform/m44.ebo), leading positional type inference for scalars and products, repeated argument checks, rank-one inference with mapped records and branch unification, recursive tagged records and replayed refinements | Inference is opt-in for the pure fragment. Refinement witnesses require predicate replay. |
| M45 |[Active tasks](examples/scopes/active.ebo), graph-valued counts and inspectable membership and witness changes, keyed incremental offline calls and resident Metal input updates | Whole-call dependency keys, complete snapshots and full contraction dispatch |
| M46 |[Feed](integration/platform/m46.ebo), typed GET, clock and process replies, [one GET planned from an OpenAPI contract](integration/openapi/README.md) with explicit grants and offline fixtures, dynamic effect contracts, ordered replay, checked handle consumption and process-isolated apply deadlines | Static lifetime traces cover literal staged readers. Arbitrary dynamic protocols and preemption inside live handlers remain open |
| M47 |[Keyed contraction](integration/platform/m47.ebo), native Metal, optional JAX XLA CPU, CUDA and TPU dispatch with StableHLO export, tuple bytecode, persistent Metal sessions, checked WebGPU pages and cross-device timing | VM delegates unsupported operations. TPU and CUDA need hardware validation |
| M48 |[Launch board](integration/board/README.md), project test discovery, RDF interface generation and checked portable releases, native and WASI runners, local registry publication, editor folding and authenticated loopback sync | Hosted registries, remote identity services and standalone AOT compilation remain outside this profile |

## RDF resources and finite discovery

The [execution guide](website/guides/execution.md) has a runnable command for each entry.

| Milestone | Available | Still open |
| --- | --- | --- |
| M49 | [Versioned RDF database](integration/platform/m49.ebo) with four quad indexes, atomic patches, revision checks and recovery of any earlier snapshot | Indexes cover the current revision only, so historical lookups rebuild and scan a snapshot. A patch cannot delete blank-node triples. One process opens a database at a time and history is never compacted |
| M50 | [SPARQL over a pinned revision](integration/platform/m50.ebo), pattern translation, RDF import, revision-gated updates, a loopback endpoint and explicitly granted federation | Each load copies the revision into memory, and local queries have no time or result limit. Translation covers positive untyped patterns. Updates and imports store a full snapshot and can normalize literals. The endpoint is loopback only |
| M51 | [Typed providers](integration/platform/m51.ebo) for files, directories, datasets, streams and web pages under host grants, with chained requests and offline replay | Receipts prove consistency, not origin or freshness. Created files and posts cannot be rolled back. Chains stop at 64 requests, `Lines` cannot be followed by another request and page scripts never run |
| M52 | [Durable processes](integration/platform/m52.ebo) with typed replies, scheduling, verified branches, read fulfillment and a resident mode | Scheduling is cooperative, sequential and limited to one invocation. Opening a journal replays all of it. Resident mode cannot fulfill reads, and `Create`, `Post` and `Lines` requests cannot be fulfilled at all |
| M53 | [Exact observation plans](integration/platform/m53.ebo) as adaptive trees, or as priced batches with a round limit over correlated cases | One to eight Boolean questions and at most 256 cases, with no guarantee for unlisted cases. Devices only count, and the search runs on CPU. The planner never acquires an observation |
| M54 | [Finite controllers](integration/platform/m54.ebo) minimized from complete tables or [reset probes](integration/platform/anonymous.ebo), with circuits, chunk summaries, schedules and instruction banks | At most 16 states and 16 actions with one Boolean output. Circuits need exactly four classes and four actions. Learning assumes deterministic resets and a correct state bound. No hardware speedup is established |

## General applications and execution

These are the tested capabilities of the M55–M60 proposal. See [functions](website/guides/functions.md) and [execution](website/guides/execution.md) for commands.

| Milestone | Available | Still open |
| --- | --- | --- |
| M55 | [Mutual tail calls](integration/general/algorithms.ebo) that reuse one frame, plus [grouping and stable sorting](integration/general/stdlib/groups.ebo) written in Ebo | At most 100,000 jumps, between single-group functions of one module with omitted or matching primitive returns. `ebo std` installs grouping and paired statistics. [Joins and numerical helpers](integration/general/supply.ebo) operate on lists. Stable sorting takes integer or text keys. XML excludes DTDs |
| M56 | [Ebo decisions on a pinned dataset](integration/general/reservations.ebo), where the host commits a checked delta or reports a refusal | Use slice and decide for indexed ground partitions. Disjoint patches use prefix revisions. Touched historical prefixes can need full snapshots |
| M57 | Ordered evaluation of a revision range on 1 to 16 workers with `ebo dataset watch` | Parallel watch uses a fixed range of standalone evaluations. Serial follow folds live revisions. Keyed actors schedule finite batches on up to 16 workers |
| M58 | Compiled expression blocks reused across revisions with `ebo dataset replay`, each result checked against the ordinary evaluator | A dataset session retains compiled blocks across requests with optional reference comparison. [Native output](integration/general/native.ebo) supports verified closed scalar programs within checked i128, and [one numeric function with inputs](examples/math/score.ebo) compared with the virtual machine on fixed rows. [Machine code](website/guides/execution.md#run-hot-functions-as-machine-code) runs the same functions in process and returns to the virtual machine when it cannot answer. A [`Float32` function](examples/math/rank.ebo) can compute [many rows in one Metal kernel](website/guides/execution.md#run-many-rows-in-one-gpu-kernel) |
| M59 | [Contractions inside ordinary functions](integration/general/dispatch.ebo) sent to a chosen device with `ebo compute` and checked against the CPU relation | Natural and Boolean products of binary matrices, up to 2²² cells per matrix and 2²⁷ products. Provenance stays on CPU, streamed calls share one XLA worker and a call with no eligible contraction fails |
| M60 | [Local warehouse service](integration/general/orders.ebo) with declared routes, revision checks and request receipts stored in the same transaction | Loopback only, serial decisions and principal-scoped routes with configurable tenant databases. RDF shipment outbox with explicit acknowledgment |

Qualification still needs physical CUDA and TPU runs, deployment-specific service hardening and large-scale workload measurements. The library covers the documented functions. Actor scheduling is local and finite, native output covers the scalar proof format and accelerator workers last until the input stream closes. Use `ebo --help` for command forms.

## Checks behind these entries

`cargo test --locked --workspace` runs the Rust suites. Five loopback tests for M48, M50, M51 and M60 need `cargo test --locked -p ebo-cli --test platform --test resources --test general -- --ignored`. The CI test jobs run `ebo-code`, `ebo-kernel` and the `adapters`, `affine`, `batch`, `resident` and `transformer` suites, so the suites for M33, M34 and M37 through M60 run locally only. The device tests need Metal, and nothing in the suites exercises an XLA target or a WebGPU adapter.

## Where we are

M0 through M30 are listed here. Later milestones are in the three tables above.

| Capability | Evidence today | Remaining boundary |
| --- | --- | --- |
| M0 · Syntax | Strict LALR parser, source spans, three entry points, binder checks, positive and negative fixtures | Surface syntax is provisional |
| M0.5 · Rust frontend | Lossless trees, recovery, syntax checks, cached outline and a namespace lint | File-level invalidation only |
| Reference answers | Independent Python checks read selected literals, matrices, routes and counts from examples | They do not execute Ebo functions |
| [Conformance probes](conformance/README.md) | Test-only model of the first request, Rust tree and Turtle checks, comparisons with SPARQL, OWL-RL and SHACL, finite discovery algorithms | Python dependencies are optional test oracles |
| M1 · Explained query | [Rust execution](docs/language.md#first-program), proof replay, [differential tests](conformance/compare_evaluator.py) and offline editor server | One local IRI graph and positive fixed-predicate patterns |
| M2 · Lossless data | [Rust datasets](docs/data.md), [interchange checks](conformance/compare_datasets.py), [formatter](crates/ebo-syntax/tests/formatter.rs) and [VS Code client](editors/vscode/README.md) | In-memory data profile 0.2 and standard RDF exports |
| M3 · Modules and patterns | [Linker](crates/ebo-modules/src/lib.rs), [pattern execution](crates/ebo-runtime/src/algebra.rs), [CLI and editor checks](crates/ebo-cli/tests/modules.rs), [independent comparisons](conformance/compare_modules.py) | Finite in-memory execution, explicit predicate completeness and open-buffer navigation |
| M4 · Types, inference and validation | [Contracts and profiles](docs/reasoning.md), [runtime](crates/ebo-runtime/tests/reasoning.rs), [CLI](crates/ebo-cli/tests/reasoning.rs), [comparisons](conformance/compare_reasoning.py) | Explicit graph views, bounded RDFS, OWL RL and SHACL Core fragments |
| M5 · Reduction and solving | [Semantics and limits](docs/solving.md), [runtime](crates/ebo-runtime/tests/solving.rs), [CLI](crates/ebo-cli/tests/solving.rs), [comparisons](conformance/compare_solving.py) | Pure residuals, finite and exact arithmetic fragments, positive recursion |
| M6 · Exchange and incremental queries | [Wire and journal profiles](docs/exchange.md), [support and edit tests](crates/ebo-runtime/tests/incremental.rs), [CLI checks](conformance/compare_exchange.py) | Scalar descriptions, single-directory text journal and positive watches |
| M7 · Linear algebra and planning | [Keyed contractions](docs/planning.md), [kernel tests](crates/ebo-runtime/tests/tensor.rs), [comparisons](conformance/compare_planning.py) | Two-edge patterns, bounded CPU kernels, exact matrices and explicit numerical checks |
| M8 · Neural messages | [Frame and gradient protocol](docs/neural.md), [source program](examples/neural/messages.ebo), [independent peer](conformance/compare_neural.py) | CPU pointwise scorer, finite first derivatives, disjoint attention and local processes |
| M9 · Interactive views | [Inspector and local host](docs/interactive.md), [assignment](examples/ui/assignment.ebo), [replay checks](conformance/compare_interactive.py) | IRI keys, local journals and a scripted host |
| M10 · Discovery | [Checked summaries](docs/checked-discovery.md), [read policies](examples/compiler/contract.ebo), [pinned comparison](conformance/compare_adapter.py) | Finite consumers, forward-only integration and local replay |
| M11 · Live eligibility | [Six revisions](examples/ui/live.ebo), [ranked actions](examples/ui/live-trace.json), [reference comparison](conformance/compare_live.py) | Finite local policies, shared-draw CPU ranking and opt-in editor proofs |
| M12 · Executable plans | [Guide](docs/execution.md), [source](examples/compiler/execute.ebo), [comparison](conformance/compare_execution.py) | Finite inputs, local immutable snapshots, forward exact weights |
| M13 · Representation discovery | [Guide](docs/representation.md), [source](examples/compiler/retain.ebo), [comparison](conformance/compare_representation.py) | Finite sets and query observers with up to eight variable positions |
| M14 · Distributed execution | [Guide](docs/distributed.md), [source](examples/compiler/distributed.ebo), [comparison](conformance/compare_distributed.py) | Local processes, immutable reads, bounded replicas and journal replay |
| M15 · Accelerator execution | [Guide](docs/accelerator.md), [source](examples/neural/device.ebo), [comparison](conformance/compare_device.py) | Optional macOS Metal, Float32 pointwise models and an independent full CPU check |
| M16 · Proof kernel | [Wire format](docs/proofs.md), [kernel](crates/ebo-kernel/src/lib.rs), [process checks](crates/ebo-cli/tests/proof.rs) | Positive Horn rules, concrete M1 rows and conditional theorems |
| M17 · Rules and reflection | [Rules](docs/logic.md), [review example](examples/logic/rules.ebo), [tests](crates/ebo-runtime/tests/logic.rs) | IRI triples and first-round supports |
| M18 · Self-hosted analysis | [Guide](docs/self-hosting.md), [RDFS](examples/logic/rdfs.ebo), [typing](examples/logic/types.ebo) | Six RDFS rules over IRI triples and a scalar expression fragment |
| M19 · Verified rule discovery | [Guide](docs/rule-discovery.md), [program](examples/logic/discovery.ebo), [tests](crates/ebo-runtime/tests/rule_discovery.rs) | Predicate specialization under explicit positive Horn templates |
| M20 · Verified compiler | [Guide](docs/verified-compiler.md), [source](examples/logic/compiler.ebo), [standalone verifier](crates/ebo-code/src/lib.rs) | Typed scalar expressions, fixed lowering policy and separate execution |
| M21 · Binary values and native tensors | [Guide](docs/binary.md) · Typed packed buffers, tensor views and SafeTensors imports | Read-only host snapshots and row-major CPU values |
| M22 · Executable skill packages | [Guide](docs/skills.md) · Portable Ebo programs, content-addressed resources and independent replay | Finite gather controllers with caller-supplied banks |
| M23 · Representation discovery for finite tables | [Guide](docs/packing.md) · Checked field projections, packed records and composed gathers | Complete finite domains and a fixed gather bank |
| M24 · Resumable evaluation | [Guide](docs/sessions.md) · Typed observations, immutable checkpoints and replay | Offline, checked CPU evaluation with deterministic recomputation |
| M25 · Deterministic relations and keyed tensors | [Guide](docs/order.md) · Canonical enumeration, stable keys, reproducible streams and numerical reductions | Finite orderable inputs and CPU reference kernels |
| M26 · Numerical linear algebra | [Guide](docs/numerical.md) · Precision-aware arrays, decompositions, rank and numerical solvers | Finite real CPU arrays with bounded work and an explicit cutoff |
| M27 · Forward and reverse differentiation | [Guide](docs/autodiff.md) · Compute gradients, tangents and cotangents on dense or keyed tensors and parameter lists. | Bounded CPU traces, explicit seeds and supported smooth operations. |
| M28 · Higher-order differentiation | [Guide](docs/higher.md) · Nest derivatives, solve differentiable systems and differentiate through optimization. | Finite smooth paths and bounded Jacobian blocks. |
| M29 · Training and checkpointed optimizers | [Guide](docs/training.md) · Train parameter trees with stable categorical loss, SGD or AdamW and deterministic restart. | Bounded CPU updates, explicit model and data pins, immutable numerical state. |
| M30 · LoRA and quantized training | [Guide](docs/adapters.md) · Train low-rank adapters over frozen dense or packed weights and train floating shadows with explicit surrogate gradients. | Int4 and Int8 row scaling, bounded CPU execution and checked packed storage. |

Run `uv run --locked python -m unittest -v` from the checkout. Keep tests offline. The syntax suite should remain usable without an ontology engine, model weights, GPU or network.

## Order of work

This table covers M0.5 through M30. Later milestones extend these and are listed with their limits above.

| Milestone | Needs | Deliverable |
| --- | --- | --- |
| [M0.5](#m05--shared-frontend) | M0 | Rust libraries and a CLI with an independent syntax reference |
| [M1](#m1--one-explained-query) | M0.5 | One source file evaluates against a local Turtle graph |
| [M2](#m2--lossless-data) | M1 term identities | Ebo dataset reader, writer and round-trip corpus |
| [M3](#m3--modules-and-pattern-algebra) | M1 | Reusable scopes, joins, projection and policy |
| [M4](#m4--types-inference-and-validation) | M2, M3 | Explicit RDFS, OWL and SHACL views |
| [M5](#m5--reduction-and-solving) | M3 | Residual expressions, exact solving, proof obligations |
| [M6](#m6--exchange-and-incremental-queries) | M2, M3, M4 | Portable descriptions, versioned storage, incremental results |
| [M7](#m7--linear-algebra-and-planning) | M3, M5 | Keyed tensor execution checked against a reference |
| [M8](#m8--neural-messages) | M6, M7 | Forward and backward contracts across a transport boundary |
| [M9](#m9--interactive-views) | M6, then M8 for learned ranking | A shortlist that survives edits and stale events |
| [M10](#m10--discovery-and-integration) | M5, M7, then M8 | Checked representation discovery and a TransDisco adapter |
| [M11](#m11--live-eligibility) | M3, M4, M6 through M9 | Incremental policy, keyed evidence, live scores and journal-backed actions |
| [M12](#m12--executable-plans) | M10, M11 | Executable read policies and exact pooling with a checked fallback |
| [M13](#m13--representation-discovery) | M10, M12 | Observable sets, minimal state, physical layouts and packed updates |
| [M14](#m14--distributed-execution) | M12, M13 | Placement and read-only workers with durable progress |
| [M15](#m15--accelerator-execution) | M7, M8, M11, M14 | Checked sparse GPU execution, gradients, immutable updates and ranked views |
| [M16](#m16--proof-kernel) | M1, M4 | Standalone proof replay and a versioned certificate format |
| [M17](#m17--rules-and-reflection) | M16 | First-class rules, evidence and reflection |
| [M18](#m18--self-hosted-analysis) | M17 | Inference and type rules written in Ebo |
| [M19](#m19--verified-rule-discovery) | M17, M18 | Verified rule discovery and reusable transformations |
| [M20](#m20--verified-compiler) | M16–M19 | Ebo compiler pipeline with independently checked outputs |
| [M21](#m21--binary-values-and-native-tensors) | M3–M5, M8 | Typed packed buffers, tensor views and SafeTensors imports |
| [M22](#m22--executable-skill-packages) | M3, M21 | Portable Ebo programs, content-addressed resources and independent replay |
| [M23](#m23--representation-discovery-for-finite-tables) | M13, M21–M22 | Checked field projections, packed records and composed gathers |
| [M24](#m24--resumable-evaluation) | M4, M6, M21 | Typed observations, immutable checkpoints and replay |
| [M25](#m25--deterministic-relations-and-keyed-tensors) | M6, M7, M21, M24 | Canonical enumeration, stable keys, reproducible streams and numerical reductions |
| [M26](#m26--numerical-linear-algebra) | M21, M25 | Precision-aware arrays, decompositions, rank and numerical solvers |
| [M27](#m27--forward-and-reverse-differentiation) | M25, M26 | Compute gradients, tangents and cotangents on dense or keyed tensors and parameter lists. |
| [M28](#m28--higher-order-differentiation) | M26, M27 | Nest derivatives, solve differentiable systems and differentiate through optimization. |
| [M29](#m29--training-and-checkpointed-optimizers) | M24, M25, M27, M28 | Train parameter trees with stable categorical loss, SGD or AdamW and deterministic restart. |
| [M30](#m30--lora-and-quantized-training) | M21, M25, M27–M29 | Train low-rank adapters over frozen dense or packed weights and train floating shadows with explicit surrogate gradients. |

M2 and M3 can progress independently once M1 fixes term identity. The query path through M4 and M6 can reach a deterministic UI without a solver or model. The numerical path through M5 and M7 can use small explicit matrices before storage is ready.

## M0.5 · Shared frontend

The [architecture](docs/architecture.md) records the Rust decision and the
boundary between the compiler and graph runtime. Keep the three entries in
agreement with the reference suite. Require lossless text recovery on invalid
inputs, correct grouping of operators and immutable analysis snapshots.

**Tooling alongside the milestones**

- **Now** — use `check`, `tree`, `symbols` and `lint`. Run [both parsers](CONTRIBUTING.md#check-the-frontend-against-the-grammar) after each grammar change.
- **M1** — `run` links atom paths and output obligations to their source ranges. `ebo lsp` serves syntax diagnostics, lint warnings and document symbols. [Tests](crates/ebo-cli/tests/lsp.rs) exercise edits, UTF-16 positions and stale versions. The server tests cover pending cancellation.
- **M2** — `fmt` and LSP formatting share the comment-preserving [Rust formatter](crates/ebo-syntax/src/format.rs). [Check idempotence and tree equality](compare_parsers.py). The [VS Code client](editors/vscode/README.md) launches the same server.
- **M3** — `doc` renders linked signatures. The [server](crates/ebo-lsp/src/navigation.rs) uses resolved scopes for completion, definitions, references and conservative rename. [Tests](crates/ebo-cli/tests/lsp.rs) cover RDF identity, shadowing and sibling importers.
- **M4** — `typecheck` and the [editor](crates/ebo-lsp/src/semantics.rs) share graph-free analysis. [Opt-in graph access](editors/vscode/README.md#inspect-graph-evidence) adds inferred types, obligations, validation reports and proof links in hover and code actions. See [diagnostics and repairs](docs/reasoning.md#diagnostics-and-repairs).
- **M5** — opt-in hovers explain reductions, outstanding guards, counterexamples, solution families and the edges supporting a least fixed point. The [solver comparison](conformance/compare_solving.py) replays exact certificates independently.

- **M11–M15** — inspect live explanations, chosen reads, retained states and placement previews in open buffers. The editor and CLI [report potential model calls](docs/accelerator.md#train-without-writing-the-model) and their host requirements. The replay inspector links each scored batch to its device receipt.
- **M16–M20** — inspect rule judgments, closure sizes, evidence, syntax nodes and verified instruction counts. Certificates and compiler artifacts also have offline CLI checkers.

## M1 · One explained query

Follow the [build contract](docs/foundations.md) and compare against
the [full expected witnesses](conformance/review.tsv). Keep the production
dependency graph separate from the optional test oracles. The [discovery
study](docs/discovery.md) informs optimization boundaries without adding
prerequisites to this milestone.

The six steps below describe the implemented slice. The [architecture](docs/architecture.md) maps each step to a library or client.

1. **Lower the existing tree.** Introduce source-located nodes for references, literals, calls, definitions, pattern signatures and facts. Reject unknown constructs at their spans. Keep bare RDF terms, lexical variables, query variables and captures distinct. Avoid dispatch by example filename or hardcoded query text.
2. **Resolve one file.** Expand the default namespace. Resolve `./review.ttl` relative to the source location under an explicit local read capability. A parse must work offline even when the dependency is missing. Execution should name the failed path and source span.
3. **Read facts.** Use a Turtle reader behind a small set-of-triples interface. Keep asserted triples and origin information. Initially support the fixture's IRIs and subclass edges. Build a snapshot with a declared reasoning profile.
4. **Prove membership.** Follow explicit subclass edges with cycle detection. Attach a derivation to each inferred membership. Bo is a Fellow and Fellow is a subclass of Researcher. A direct type assertion such as Cy's has a different explanation.
5. **Match and project.** Evaluate the pattern as compatible bindings. Its private topic variable must match on both works. Project distinct ordered columns `?r, ?w` and retain all witness links per output key.
6. **Expose the result.** Add an evaluation entry point separate from parsing. Provide deterministic machine-readable bindings and a readable `why` trace with references to the underlying triples. Return a clear diagnostic for an unsupported call or an absent requested row.

**Acceptance fixture**

| Run on a fresh copy unless specified | Rows | Topic witnesses | Expected trace |
| --- | ---: | ---: | --- |
| Original with subclass reasoning | 7 | 9 | Bo/b1 has graphs and logic plus the subclass step |
| Remove b1's logic edge | 7 | 8 | Bo/b1 remains with graphs |
| Also remove b1's graphs edge | 6 | 7 | Bo/b1 disappears, Bo/b2 remains |
| Original with inference disabled | 5 | 6 | Bo lacks a direct Researcher assertion |

Run from a different working directory. Reverse triple order, rename the private variable and reformat onto one line. Compare projected keys and supporting RDF terms. A model, remote loader, general OWL reasoner and optimizer are unnecessary for this milestone.

## M2 · Lossless data

**Implemented in Rust.** The [reader](crates/ebo-data/src/lower.rs) builds a default graph and a named graph catalogue with one scope for blank nodes per load. The [writer](crates/ebo-data/src/write.rs) regenerates triples with explicit list cells and preserves quotation. The [data profile](docs/data.md) specifies IRI spelling, escapes, language direction, lexical forms, version selection and when to refuse an export.

**Exit checks.** [Reader tests](crates/ebo-data/tests/data.rs) cover the two badge terms in [identity](examples/data/identity.ebo), the shared room, empty graph and unasserted employer in [sources](examples/data/sources.ebo), and the nested lists in [itinerary](examples/data/itinerary.ebo). [Isomorphism tests](crates/ebo-data/tests/isomorphism.rs) check a single mapping across the catalogue and all graphs. The [interchange suite](conformance/README.md#m2-acceptance) compares all ten data examples with handwritten TriG and checks the export matrix.

M2 reads Ebo data directly. The M1 evaluator retains its IRI-only Turtle input. [M3 dataset queries](examples/queries/dataset.ebo) select a default or named graph and keep source occurrences with their evidence.

## M3 · Modules and pattern algebra

**Implemented in Rust.** [Execution contract](docs/modules.md) · [Namespace and shared-variable checks](conformance/README.md#m3-acceptance) · [Runtime tests](crates/ebo-runtime/tests/modules.rs)

- Register local names and exports before following imports. Resolve vocabulary suffixes by exact concatenation and module names by export lookup. Support lexical shadowing, explicit default lookup, chained static names and checked dynamic selection. Missing or ambiguous bindings need origin traces.
- Resolve [positive re-exports](examples/names/cycle-a.ebo) by finite least fixed point. Keep ungrounded names unresolved and diagnose strict initialization cycles separately. Verify the [independent propagation model](test_namespaces.py) against the linker on all 1,728 three-module cases. For the first module the reference gives 224 missing, 1,024 unique and 480 ambiguous results.
- Track source location, pinned content, instance, RDF term identity and blank-node scope separately. Test [shared vs fresh instances](examples/names/instances.ebo). Link without executing top-level queries. Support local sources first. Require explicit network access, pinned content and an offline cache for remote modules.
- Allocate lexical binding identities and fresh private variables per invocation. Define projection, compatible joins, union over matching schemas, anti-join with declared completeness, and grouping by distinct keys.
- Explain exclusions from a finite candidate pool. Preserve the difference between missing positive evidence, a policy exclusion and incomplete input.

**Exit.** Link [library](examples/queries/library.ebo) through both import forms. [Shared witnesses](examples/queries/witnesses.ebo) returns Bo and Cy versus all four. [Shortlist](examples/queries/shortlist.ebo) returns Bo and Eli. Give Cy's single work and Di's shared employer as separate reasons. [Remote](examples/queries/remote.ebo) must parse offline and fail to link without the pinned module.

## M4 · Types, inference and validation

**Implemented.** [Run the independent comparisons](conformance/README.md#m4-acceptance) or inspect [the support tables](docs/reasoning.md). The implementation uses the following acceptance criteria.

- Separate a type assertion in data, a condition in a match, a signature obligation and a SHACL target. Keep all candidates with diagnostics during inspection and require every promise for a fully checked result.
- Add declared RDFS domain, range and subclass support. Publish a support table for an OWL RL subset. Separate equality propagation from explicit alias canonicalization. Keep inconsistency distinct from a failed search.
- Validate against a selected view. Start with target nodes, target classes, paths, counts and class membership. Add qualified counts and logical shapes. Preserve focus node, path, originating constraint and witness in reports. Compare to an independent SHACL implementation on the supported fragment.

**Exit.** Exercise [hints](examples/queries/hints.ebo), [targets](examples/reasoning/targets.ebo), [qualified counts](examples/reasoning/qualified.ebo), [existence](examples/reasoning/existence.ebo), [aliases](examples/reasoning/aliases.ebo) and [anonymous employers](examples/reasoning/anonymous.ebo). Refuse to manufacture a named employer from an existential. Detect a shape whose inferred target set changes.

## M5 · Reduction and solving

Implemented in the [Rust kernel](crates/ebo-runtime/src/exact/mod.rs). The [guide](docs/solving.md) describes the supported methods and explicit failure states. The [closure example](examples/queries/closure.ebo) connects graph inference, positive recursion and a numerical constraint.

- Share demanded pure nodes within a compatible snapshot and arithmetic policy. Reduce closed subexpressions, retain free variables and obligations, and resume with new bindings. Avoid evaluating unchosen branches.
- Implement directed reductions with evidence. An ordinary RDF statement about a law grants no rewrite authority. Check assumptions such as a nonzero denominator. Reject inconsistent proof environments for global rewrites.
- Distinguish a witness, unique answer, family, proved emptiness, unsupported operation and budget exhaustion. Add bounded enumeration and exact linear solving before considering general search. Give monotone recursive patterns explicit least-fixed-point semantics.

**Exit.** [Reduction](examples/math/reduction.ebo) resumes to 22 without rescoring. [Open questions](examples/math/open.ebo) preserves an infinite threshold range. [Matrix](examples/math/matrix.ebo) yields a unique solution, family and contradiction. [Recursion](examples/queries/recursion.ebo) excludes d. A failed solver must never silently return zero rows.

## M6 · Exchange and incremental queries

Implemented in Rust. [Send an expression and replay an edit](docs/exchange.md) or run [the live example](examples/queries/live.ebo). The [acceptance comparison](conformance/README.md#m6-acceptance) checks the CLI against SPARQL and explicit target sets.

- Specify a portable RDF vocabulary for expressions, binder references, explicit captures, dependency versions and capabilities. Decode as inert data. Check authority independently before executing a description. Preserve free variables in [binder round trips](examples/math/binders.ebo).
- Retain asserted facts, derived facts and proof dependencies separately. Add immutable snapshots, named additions and removals, stale-base rejection and a rebuildable index. A deletion retracts a conclusion only after the last support disappears.
- Maintain selected projections and counts. Compare incremental evaluation with a clean rebuild after every edit, including a changed ontology or target set. Track evidence-only changes even when result keys stay identical.

**Exit.** Reproduce [what-if](examples/queries/what-if.ebo) and the deletion in [aliases](examples/reasoning/aliases.ebo). Round-trip [code as data](examples/data/program.ebo) without invoking it. Recover the last committed snapshot after an interrupted update. Decide the text and binary compatibility policy before shipping a persistent store.

## M7 · Linear algebra and planning

Implemented in Rust. [Run the CPU planner](docs/planning.md) or inspect the [acceptance checks](conformance/README.md#m7-acceptance).

- Describe a weighted relation by axes, key order, element algebra, missing value and snapshot. Lower a suitable fragment to sparse contraction. Keep Boolean existence, path counts, distinct work counts and provenance as separate requests.
- Require axis alignment and explicit conversion. Keep exact arithmetic separate from tolerance-based kernels. Validate inverse, adjoint and gradient contracts independently.
- Introduce a reference plan followed by alternatives using indexed joins, bitsets, sparse and dense kernels. Record legality, estimated work, transferred bytes and measured costs. Fall back to the reference when a law lacks evidence.

**Exit.** [Contraction](examples/math/contraction.ebo) gives distinct counts 2, 1, 2, 2. [Axes](examples/neural/axes.ebo) catches the 4 versus 5 error. [Placement](examples/compiler/placement.ebo) changes dense multiplication preference at the second vector. Use device measurements before making any speed claims.

## M8 · Neural messages

Implemented in Rust. [Run a two-way exchange](docs/neural.md) and [verify the protocol](conformance/README.md#m8-acceptance).

- Specify a versioned frame with keys, dimensions, dtype, model identity, snapshot, space, masks and optional backward route. Serialize metadata and payload separately. Check alignment before compute. Distinguish a proposal from an accepted assertion.
- Test transport in one process, then between two independent endpoints. Compare to a single-host reference with identical inputs, parameters and stochastic choices. Measure payload, metadata, latency, memory and numerical deviation.
- Verify gradients for repeated rows and shared choice. For pooled attention, require disjoint shards, a fixed query and head, an empty-pool policy and stable log mass. Decide tolerances per dtype.

**Exit.** [Routing](examples/neural/routing.ebo) sums gradients to 1 and 9. [Backward](examples/neural/backward.ebo) rejects a forward-only optimization. [Attention](examples/neural/attention.ebo) separates 5 from 3.5. [Stable merge](examples/neural/stable.ebo) avoids overflow. Reject a stale frame, incompatible model revision and missing key.

## M9 · Interactive views

Implemented for local execution. [Replay the edits and actions](docs/interactive.md) or [check the independent comparison](conformance/README.md#m9-acceptance).

- Build a pure view from an immutable result. Identify each occurrence by a stable semantic key. Reconcile reranks, selection, focus, pending state and evidence updates independently.
- Emit event descriptions with a base snapshot. Check policy and capability at commit. Require a fresh eligibility check for stale events. Keep hypotheses visibly separate from approvals.
- First render a deterministic shortlist. Add a ranker only after M8. Define fallback behavior when a model is unavailable. A score may reorder eligible rows and cannot silently grant eligibility.

**Exit.** [Cards](examples/ui/cards.ebo) preserves selection across reranking. [Review](examples/ui/review.ebo) rejects a stale click after Bo loses b2. [Assignment](examples/ui/assignment.ebo) keeps Eli's key. [Hypotheses](examples/ui/hypotheses.ebo) adds no employer edge without an explicit authorized action.

## M10 · Discovery and integration

The [Rust implementation](docs/checked-discovery.md) lowers selected resolved
consumers and audits finite protocols. The [design study](docs/discovery.md)
covers the mathematical arguments. Run the [independent comparison](conformance/compare_discovery.py)
to replay the certificates. The [adapter test](conformance/compare_adapter.py)
additionally requires local access to the pinned TransDisco code.

1. **Derive observations.** Start with a finite consumer, an explicit edit policy and a fixed view. Infer relevant keys and distinguishing operations. Enumerate worlds only in the reference model. Given an unsafe merge, return the smallest separating edit.
2. **Discover a representation.** Group identical observation columns. For normalized mixtures with linear encoders, extend the constant row to a basis, derive an affine decoder and verify reconstruction exactly. Reproduce 2, 6 and 16 deterministic states and 1, 5 and 15 linear coordinates for [asserted employers](examples/compiler/observations.ebo). Report bits and scalar dimensions separately.
3. **Search beyond linear summaries.** Discover the missing shared-choice statistic and attention mass without supplying the answers as primitives. Expose the search grammar, counterexamples and budgets. Reject the [top-two shortcut](examples/neural/top-two.ebo). Compare a value-sensitive summary with requesting a second message.
4. **Connect to TransDisco.** Pin an Ebo revision. Map one existing operation to typed input, forward output, gradient contract and evidence. Compare against its existing implementation before replacing anything. Keep measurements and negative findings in the research project. A shared implementation needs agreement on supported inputs, behavior, reproducibility and ownership.
5. **Audit representation and reads.** Derive assertion bits from a positive query and its support paths. Replay the learner under incomplete evidence and after boundary certification. Compare direct membership with witnesses and an independent probability observer. Check bounded batch reads, correlated erasures and delayed delivery separately.

**Exit.** Every chosen replacement comes with assumptions, a checkable decoder or equivalence argument, and a reference fallback. A failed search reports its limits. Quantum and photonic [process examples](examples/compiler/processes.ebo) remain design stress tests outside this delivery sequence.

## M11 · Live eligibility

Run the [review policy](docs/live.md) over a tracked graph with explicit
author and employer completeness. Keep alternative topic witnesses per
paper, count distinct works and reevaluate blockers on insertion or
retraction. Preserve the selected reason independently of membership.

1. Maintain projections, joins, unions, thresholds and exclusions by
   shared public columns. Expose the plan, work counters, unresolved
   exclusions and any signature fallback.
2. Use one revision for eligibility and ranker features. Preserve
   evidence, score, handles, selection and pending intents separately.
   Keep authorization and eligibility checks at the current journal head.
3. Check each step against clean saturation, ordinary evaluation and fresh
   scoring. Cross-check the bounded graph family independently. Measure
   maintenance and proof expansion separately.

**Exit.** [Live](examples/ui/live.ebo) keeps Bo through the first topic
deletion, drops Bo on the second, restores the row and explains a later
employer conflict. The [action script](examples/ui/live-trace.json)
distinguishes stale eligible and ineligible proposals, and one authorized
retry returns the original receipt. All decisions and the journal contents
agree with the unranked execution. The [acceptance suite](conformance/README.md#m11-acceptance)
also checks authorship, inference, proof-only changes and open inputs.

## M12 · Executable plans

[Run the chosen observer](docs/execution.md) against an immutable snapshot.
Verify the reachable policy against all supported answers before exposing
it to the runner. Separate a denied read, failed guard, search limit,
unknown decision and cancelled request.

**Exit.** Membership, witness counts and exclusion reasons agree with
independent checks on every assignment of their respective eight bits.
Reject stale or conflicting replies. Execute the discovered two-scalar
weighted mean and compare it with the ordinary normalized sum.

## M13 · Representation discovery

[Derive a representation](docs/representation.md) from observations
under the declared point edits. Compare bitmap, index, minimized state,
residual program and a checked predictor on the same inputs. Separate
logical state count from actual serialized bytes.

**Exit.** The set and assertion fixtures have independently reproduced
partitions. Every selectable layout round-trips and commutes with every
allowed edit. Present a distinguishing sequence when merging two states
would lose an answer. Reject invalid payloads, operations and revisions.

## M14 · Distributed execution

[Place the reviewer query](docs/distributed.md) across permitted sites.
Minimize modeled read costs subject to capacity and declared failures.
Keep source previews inert. Run separate worker processes only through
an explicit host with a revision and live grants.

**Exit.** Replay all bounded worlds and receive orders. Restart between
fragments, lose a worker and compare the completed result with the
reference. Detect mixed revisions, revoked access and damaged history.

## M15 · Accelerator execution

[Score a graph and update its model](docs/accelerator.md). Preserve the
private paper identity through contraction, bind reverse execution to
the actual score receipt and compare the device outputs to a separate
CPU evaluator. Require exact scores for ranking and proposals.

**Exit.** Check sparse and dense inputs, masked draws, gradients and
three successive updates. Report the device actually used. Refuse a
stale score axis or absent return grant. The [end-to-end
program](examples/compiler/pipeline.ebo) agrees across the execution
tree, stored register, placement preview, worker processes and live
view at each of the first three snapshots.

## M16 · Proof kernel

[Issue and verify](docs/proofs.md) positive row certificates across processes.
Keep the theory, assumptions and goal under the caller's control.

**Exit.** Verify both Bo/b1 bindings against raw assertions. Reject mixed
topics, self references, unused steps, out-of-scope rules and changed requests.
Check symbolic composition with rigid parameters disjoint from constants.

A [Lean model](lean/README.md) of the kernel is proved sound and compared with
the Rust code on valid and damaged certificates.

## M17 · Rules and reflection

[Construct rules and evidence](docs/logic.md) with ordinary expressions.
Verify both alternative topic supports through reflection and require the
caller to select the expected goal, theory and snapshot independently.

**Exit.** Match the native review answers, preserve a diamond under a
one-edge retraction and reject private capture and invalid scope.

## M18 · Self-hosted analysis

Run inference and type analysis from source using the M17 engine. Reflect
scalar syntax with occurrence identities and shared definition references.

**Exit.** Compare 256 RDFS graphs and eight addition/equality combinations.
Replay a type error and distinguish an unknown cycle from a refutation.

## M19 · Verified rule discovery

Propose reusable rules from examples and reject correlations unsupported by
the original theory. Keep discovery limits distinct from counterexamples.

**Exit.** Recover 4 proved candidates out of 30. Expand all shortcut
applications and replay 158 membership claims on 68 held graphs.

## M20 · Verified compiler

Select and wire scalar instructions in [Ebo](examples/logic/compiler.ebo).
Replay each compiled register in a separate process using the original
source, pinned policy and M16 kernel. Keep execution explicit.

**Exit.** Match the native evaluator and Python oracle on 104 programs.
Reject altered operands, proof omissions, stale inputs and producer rules.
Verify 31 obligations for the nine-instruction sample and return true.

## M21 · Binary values and native tensors

Load a typed table from a literal, inline bytes or a local binary module.
Validate dimensions, ranges, padding and offsets. Keep inspection bounded.

**Exit.** Compare all 64 E183 kernel inputs in three representations. Read
and write Python SafeTensors fixtures with byte-exact payloads.

## M22 · Executable skill packages

Package local dependencies and complete reference evidence without executing
the source. Bind operations by logical identity and exact map contents.

**Exit.** Require an external pin for source execution. Reproduce the E183
24-event trace, reject false evidence and recover byte-identical packages.

## M23 · Representation discovery for finite tables

Infer widths and essential input axes from a total function. Compare groupings by encoded bytes and record accesses. Preserve graph witnesses on the reference relation. For a [skill package](docs/skills.md), compose gathers, price alternatives under a declared reuse count and storage budget, and check each proposed decoder against every case. See the [finite table guide](docs/packing.md).

**Exit.** Recover two one-byte record types and 32 bytes of controller data from E183. Independently check all 64 transitions, 1,024 routing coordinates and 24 requested steps. Reject ambiguous relations, missing keys, altered records, stale banks and budgets below the smallest searched layout.

## M24 · Resumable evaluation

Replay the same selected binding with a typed receipt prefix. Reject stale inputs, malformed replies, duplicate conflicts and attempts to use a receipt as authority. See the [guide](docs/sessions.md) and [worked example](examples/training/session.ebo).

## M25 · Deterministic relations and keyed tensors

Keep occurrence order, logical keys and physical slots separate. Check closed minima with partition evidence, alternative reduction policies and all pairs of three-key permutations. See the [guide](docs/order.md) and [worked example](examples/training/keys.ebo).

## M26 · Numerical linear algebra

Expose rank, conditioning and residuals. Verify singular factors before reuse. Compare dense operations and minimum-norm solutions to NumPy in both precisions. See the [guide](docs/numerical.md) and [worked example](examples/training/solve.ebo).

## M27 · Forward and reverse differentiation

Check scatter accumulation for repeated indices, alignment of keyed cotangents, inactive inputs, seed shapes, singular derivatives and independent directional differences. Compare both directions with PyTorch on composed operations. See the [guide](docs/autodiff.md) and [worked example](examples/training/gradients.ebo).

## M28 · Higher-order differentiation

Verify captured variables and formal arguments independently. Compare Hessian actions to dense derivatives and unrolled learning-rate derivatives to PyTorch. Preserve linear-solve failure conditions. See the [guide](docs/higher.md) and [worked example](examples/training/higher.ebo).

## M29 · Training and checkpointed optimizers

Compare each update, parameter, gradient and moment with PyTorch. Restore in a fresh process, preserve the next draw, reject stale or malformed inputs, and retain immutable initial values. See the [guide](docs/training.md) and [worked example](examples/training/fit.ebo).

## M30 · LoRA and quantized training

Compare storage bytes, merged predictions, gradients, moments and resumed updates against independent CPU references. Preserve the derivative at zero initialization and exercise adapters inside a causal Transformer. See the [guide](docs/adapters.md) and [worked example](examples/training/adapters.ebo).

## Decisions to revisit

| Before | Question | Test that exposes the choice |
| --- | --- | --- |
| M2 | Which RDF constructs and encodings are guaranteed lossless? | Shared blanks across two graphs and a quoted triple |
| M3 | Top-level bindings are exported. Linking reads static imports under the explicit [project policy](docs/modules.md#where-sources-come-from). | Two aliases for one source and an unavailable URL |
| M3 | Should qualification ever traverse RDF properties? | [Two cities](examples/names/traversal.ebo) require explicit graph scope and cardinality |
| M4 | Inspection keeps candidates with E004. `run --checked` withholds unproved results. | [Cy](examples/queries/hints.ebo) has opted in but lacks class evidence |
| M5 | An oriented rule requires a rechecked proof and must preserve domain and guard obligations. | [Integer addition vs signed zero](examples/compiler/laws.ebo) and [cancellation](examples/compiler/guarded.ebo) |
| M6 | Persist the assertion log. Rebuild alternative supports and assignment indexes. | Delete one of two alternative supports |
| M8 | Which precision, stochastic and gradient observations matter? | Two equal forward outputs with different backward rules |
| M10 | When may projects share a runtime? | One independently reproduced operation with matching evidence |
