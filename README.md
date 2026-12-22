# Ebo

**A programming language for knowledge graphs, neural computation and independently checked programs.**

Can two operations give identical predictions and train differently? In Ebo,
two quantizers return the same weights, yet one passes a gradient and the
other stops it. Ebo lets you specify and test which behavior must survive
a change in representation.

[Vision & Research](https://lyxsus.github.io/ebo/vision.html) · [Documentation](https://lyxsus.github.io/ebo/) · [Playground](https://lyxsus.github.io/ebo/playground.html) · [Interactive experiments](https://lyxsus.github.io/ebo/labs.html)

| Try it | What you can check |
| --- | --- |
| [Start with a complete program](https://lyxsus.github.io/ebo/programs.html) | Run a café order, a repair dispatch or a supplier comparison and change the inputs. |
| [Build a checkout in three files](https://lyxsus.github.io/ebo/modules.html#price-a-cart-in-three-files) | Follow a private shipping rule through its public prelude and find each import in the [standard library](https://lyxsus.github.io/ebo/std.html). |
| [Run Atlas offline](integration/atlas/README.md) | Train a reviewer ranker, inspect evidence across edits, resume a missing input and load the public model in another project. |
| [Transfer a controller in your browser](https://lyxsus.github.io/ebo/playground.html#skill) | Extract 64 transitions, run new inputs and catch a corrupted route. |
| [Train a small Transformer](docs/adapters.md) | Compare adapter weights, gradients and optimizer state with PyTorch. |
| [Use a group-64 checkpoint](docs/affine.md) | Run a packed four-bit Qwen3 decoder or train low-rank factors with bounded [chunked derivatives](docs/higher.md#chunked-means-and-second-derivatives). |
| [Keep a model live](docs/sessions.md#resident-execution) | Send typed observations on one local stream and restore the same trajectory from a checkpoint. |
| [Follow a decision](docs/live.md) | Remove a fact and see why an explanation changes before the answer does. |
| [Check a compiled program](docs/verified-compiler.md) | Independently verify 31 proof steps before executing nine scalar instructions. |

Ebo is experimental. The Rust runtime, finite controller and scalar proof
checker have different scopes. [Reproduce the results and inspect their limits](docs/research.md).

[MIT license](LICENSE) · [Contributing and release checks](CONTRIBUTING.md) · [Neural CI](https://github.com/lyxsus/ebo/actions/workflows/neural.yml)

## Language and runtime

[Packages and preludes](docs/packages.md) · [Records and structural capabilities](docs/structures.md) · [Graph paths and relationships](docs/paths.md) · [Keyed features and uncertainty](docs/keyed-features.md)

[Examples and counterexamples](examples/README.md) · [Data profile](docs/data.md) · [Modules and patterns](docs/modules.md) · [Types and reasoning](docs/reasoning.md) · [Reduction and solving](docs/solving.md) · [Exchange and edits](docs/exchange.md) · [Linear algebra](docs/planning.md) · [Neural messages](docs/neural.md) · [Interactive views](docs/interactive.md) · [Live policy](docs/live.md) · [Executable plans](docs/execution.md) · [Representation discovery](docs/representation.md) · [Distributed execution](docs/distributed.md) · [Accelerator execution](docs/accelerator.md) · [Proofs](docs/proofs.md) · [Rules](docs/logic.md) · [Self-hosted analysis](docs/self-hosting.md) · [Rule discovery](docs/rule-discovery.md) · [Verified compiler](docs/verified-compiler.md) · [Roadmap](ROADMAP.md) · [Architecture](docs/architecture.md) · [Foundations](docs/foundations.md) · [Checked discovery](docs/checked-discovery.md)

Ebo supports RDF data and typed queries.
The Rust implementation reads and writes **Ebo datasets**, links modules
and evaluates **composable patterns** over Turtle and Ebo graphs. It checks
type contracts, derives facts in explicit RDFS and OWL profiles, and validates
a SHACL Core subset. Answers retain their witnesses, rule steps and policy
exclusions. The same evaluator reduces open expressions, solves exact
constraints, checks guarded rewrites and explains recursive reachability.
It tracks changing answers and proofs across edits to a local journal.
It lowers two-edge patterns to keyed contractions and checks alternative
CPU plans against a reference. It can send keyed neural frames to a separate
process and check both predictions and gradients. Its local view inspector
follows selection, evidence and pending actions across graph edits.
The full reviewer policy can update one group at a time and rescore
only the eligible rows whose inputs changed. The [combined example](examples/compiler/pipeline.ebo)
compares one decision across a query plan, a mutable index, read-only
workers and a ranked view. A macOS Metal backend can compute sparse
counts, scores, gradients and parameter updates with a full CPU check.
It can derive a finite summary from a consumer, check the update laws and
show the shortest edit separating two inputs. Ebo rules can derive types,
propose and prove shortcuts, and compile scalar expressions to instructions
that a standalone verifier checks against source. It also ships an offline
frontend, formatter and language server. The independent
**v0.2 grammar** and the reference evaluator use Python. The grammar covers
more of the draft language than the runtime.

```text
:: = <https://example.org/review/>.
bo: Researcher, Reviewer { employer lab, west; topic graphs, logic }.
```

The record describes six triples. Whitespace has no structural meaning.
One colon introduces class assertions, two qualify a name, commas add values,
semicolons separate properties and a period ends the statement.

[Binary values and native tensors](docs/binary.md) · Typed packed buffers, tensor views and SafeTensors imports

[Transformer inference](docs/transformers.md) · CPU and Metal inference, local GPT-2 and Qwen3 checkpoints and an independent Python runner

[Executable skill packages](docs/skills.md) · Portable Ebo programs, content-addressed resources and independent replay

[Representation discovery for finite tables](docs/packing.md) · Checked field projections, packed records and composed gathers

## Numerical computing and training

- [M24 · Resumable evaluation](docs/sessions.md) · Typed observations, immutable checkpoints and replay
- [M25 · Deterministic relations and keyed tensors](docs/order.md) · Canonical enumeration, stable keys, reproducible streams and numerical reductions
- [M26 · Numerical linear algebra](docs/numerical.md) · Precision-aware arrays, decompositions, rank and numerical solvers
- [M27 · Forward and reverse differentiation](docs/autodiff.md) · Compute gradients, tangents and cotangents on dense or keyed tensors and parameter lists.
- [M28 · Higher-order differentiation](docs/higher.md) · Nest derivatives, solve differentiable systems and differentiate through optimization.
- [M29 · Training and checkpointed optimizers](docs/training.md) · Train parameter trees with stable categorical loss, SGD or AdamW and deterministic restart.
- [M30 · LoRA and quantized training](docs/adapters.md) · Train low-rank adapters over frozen dense or packed weights and train floating shadows with explicit surrogate gradients.

## Native applications

Current limits for each entry are listed [with the implementation status](ROADMAP.md#native-applications).

- [M31 · Affine four-bit weights](docs/affine.md) · Run and differentiate packed weights in groups of 32 or 64 on CPU and Metal.
- [M32 · Sharded models](docs/affine.md#m32--local-sharded-models) · Link local SafeTensors shards as one verified namespace.
- [M33 · Branching investigation](integration/investigation/README.md) · Fork KV and recurrent state across a tree and compare with recomputation.
- [M34 · Larger activations](integration/investigation/README.md#m34--larger-activations) · Opt into larger arrays and rectangular causal attention.
- [M35 · Activation replay](docs/higher.md#m35--activation-replay) · Recompute a layer during differentiation instead of keeping its tape.
- [M36 · Local evidence selection](integration/investigation/README.md#m36--local-evidence-selection) · Read local documents, tokenize chat prompts and score passages.
- [M37 · Checked calls and closed alternatives](website/guides/syntax.md#closed-alternatives) · Validate variants, scalar type arguments and direct tail calls.
- [M38 · Source libraries and data formats](website/guides/std.md#a-source-library-for-small-collections) · Use text, regex, path, CSV and JSON functions with embedded Ebo modules.
- [M39 · Ordered streams and scoped readers](website/guides/execution.md#ordered-streams-and-explicit-replies) · Process JSON lines on bounded workers and inspect effects.
- [M40 · Register plans and bytecode](website/guides/architecture.md#execute-expression-bytecode) · Trace and profile expressions against the evaluator.
- [M41 · Durable local state](website/guides/live.md#local-transactional-inventory) · Commit transactions, subscribe to revisions, serve on loopback and call Ebo from C.
- [M42 · Developer tools](website/guides/cli.md#from-an-empty-directory-to-tested-code) · Scaffold, test, debug, benchmark and bundle a program.
- [M43 · Records, maps and patches](website/guides/patterns.md#comprehensions-and-persistent-maps) · Group answers, update persistent maps and reverse graph changes.
- [M44 · Type inference and refinements](website/guides/functions.md#inspect-polymorphic-functions-and-validate-recursive-data) · Infer types for pure functions and check recursive data.
- [M45 · Maintained results](website/guides/live.md#maintain-keyed-computations) · Turn watched counts into RDF and recompute only the keys that changed.
- [M46 · Granted observations and replay](website/guides/execution.md#replay-a-feed-without-credentials) · Grant HTTP, clock and process requests, then replay them offline.
- [M47 · Keyed contraction on devices](website/guides/accelerator.md#contract-two-rdf-relations-on-a-device) · Compare Metal, XLA and WebGPU counts with an exact CPU plan.
- [M48 · Releases and local publication](integration/board/README.md) · Test, package and publish an RDF project and run it natively or on WASI.

## RDF resources and finite discovery

Current limits for each entry are listed [with the implementation status](ROADMAP.md#rdf-resources-and-finite-discovery).

- [M49 · Versioned RDF database](website/guides/execution.md#versioned-rdf-database) · Commit, patch, query and restore quad snapshots.
- [M50 · SPARQL on a pinned revision](website/guides/execution.md#query-a-pinned-rdf-snapshot) · Translate patterns, import RDF, update by revision and serve on loopback.
- [M51 · Typed providers](website/guides/execution.md#read-a-catalog-through-typed-providers) · Read files, datasets, streams and web pages through grants and replay the receipts.
- [M52 · Durable processes](website/guides/execution.md#resume-a-loan-review) · Schedule, branch and resume journaled programs with typed replies.
- [M53 · Observation plans](website/guides/execution.md#discover-an-adaptive-rdf-observation-plan) · Find the cheapest questions for a finite Boolean decision.
- [M54 · Finite controllers](website/guides/execution.md#synthesize-a-finite-rdf-controller) · Synthesize a controller from complete tables or reset probes.

## General applications and execution

Current limits for each entry are listed [with the implementation status](ROADMAP.md#general-applications-and-execution).

- [M55 · Mutual tail calls and list algorithms](website/guides/functions.md#compute-shortest-paths) · Reuse frames between functions and group or sort small lists in Ebo.
- [M56 · Decisions on a dataset](website/guides/execution.md#commit-an-ebo-decision-against-an-rdf-revision) · Let an Ebo function propose a delta that the host checks and commits.
- [M57 · Revision history in parallel](website/guides/execution.md#watch-a-bounded-rdf-history-in-parallel) · Evaluate a fixed range of revisions with ordered output.
- [M58 · Reused bytecode](website/guides/execution.md#reuse-bytecode-across-snapshots) · Keep compiled blocks across revisions and check every result.
- [M59 · Device contractions in functions](website/guides/execution.md#compose-accelerated-joins-inside-a-function) · Send eligible matrix products to a device and check each result on CPU.
- [Automatic parallel evaluation](docs/parallel.md) · Inspect dependencies and run independent definitions on bounded CPU workers with optional checked Metal dispatch.
- [M60 · Local warehouse service](website/guides/execution.md#serve-a-local-inventory-application) · Serve Ebo handlers on loopback with revision checks and durable receipts.

## Try Ebo

**New to Ebo?** Try the [Quickstart](https://lyxsus.github.io/ebo/quickstart.html) or [run the three examples locally](examples/quickstart/README.md).

[Query DBpedia](https://lyxsus.github.io/ebo/dbpedia.html) to follow Berlin’s country link, save a local RDF snapshot and join it with live data. The [query files and offline fixture](integration/dbpedia/README.md) work from this checkout.

[Run the HTTP protocol in Ebo](docs/http-server.md) to see how Ebo parses requests and writes replies. The default serves one connection at a time. [Try asynchronous mode](https://lyxsus.github.io/ebo/http-server.html#serve-connections-concurrently) with up to 16 active connections. The [Quickstart route](examples/quickstart/server.ebo) uses the separate authenticated dataset host.

```sh
cargo run --locked -p ebo-cli --bin ebo-http -- --async 8080 32
```

Here 32 is the total number of connections the server will accept before exiting.

On a Metal-capable Mac, [serve RDF counts with Metal](https://lyxsus.github.io/ebo/http-server.html#serve-rdf-counts-with-metal). Stop the previous server first, then run this command.

```sh
cargo run --locked -p ebo-cli --bin ebo-http -- --async --metal 8080 4
```

In another terminal, run `curl --noproxy '*' http://127.0.0.1:8080/depot/a`. Ebo validates the depot on the CPU, runs two GPU contractions and checks the result against an independent RDF query before returning **3 items of 2 kinds**. The [depot walkthrough](integration/http/README.md) covers all four requests. One compute job can run at a time, with no CPU fallback.

[Name a tune on the CPU and GPU](docs/tune-server.md) serves several requests at once. Each worker reads the notes on the CPU, matches them against a songbook on the GPU with `--metal` and picks the winner on the CPU. It also runs without a GPU.

Use stable Rust from the repository root. The binary is called `ebo`.
For an existing checkout, see [moving to Ebo](docs/migration.md) before
opening an older journal or sending packets to an older peer.

```sh
cargo build --locked
target/debug/ebo roundtrip --check examples/data.ebo
target/debug/ebo roundtrip examples/data.ebo | cmp - examples/data.ebo
target/debug/ebo export --format trig examples/data.ebo
target/debug/ebo fmt --check examples/data.ebo
target/debug/ebo run examples/review.ebo
target/debug/ebo run --json examples/review.ebo
target/debug/ebo link examples/queries/shortlist.ebo
target/debug/ebo run examples/queries/witnesses.ebo
target/debug/ebo run examples/queries/shortlist.ebo
target/debug/ebo doc examples/queries/library.ebo
target/debug/ebo typecheck examples/reasoning/contracts.ebo
target/debug/ebo run --checked examples/reasoning/inference.ebo
target/debug/ebo run --json examples/reasoning/targets.ebo
target/debug/ebo run --select answer examples/math/reduction.ebo
target/debug/ebo run --checked examples/math/constraints.ebo
target/debug/ebo run --json examples/math/matrix.ebo
target/debug/ebo run examples/queries/closure.ebo
cargo run --locked -- check examples/review.ebo
cargo run --locked -- check --start dataset examples/data.ebo
cargo run --locked -- symbols examples/review.ebo
echo 'A @ B @ x + b' | cargo run --locked -- tree --start expression -
echo 'namespace org "urn:org:".' | cargo run --locked -- lint -
```

`check` checks syntax and local binders. `tree` prints the concrete syntax tree
including comments and erroneous fragments. `symbols` lists complete top-level
definitions with one-based positions. `lint` adds a warning for the legacy
namespace spelling. These four commands accept a file or stdin (`-`) and
never open graph dependencies. The `run` command evaluates a program from
a source file so the host can scope local reads.

## Modules and pattern algebra

Start with an explicit [package](docs/packages.md). In edition `"2027"`,
bindings are private until exported with `pub`. A prelude is an ordinary
namespace. Opening a projection brings just the listed declarations into
scope. The following [program](examples/scopes/explicit.ebo) returns 14.

```ebo
{ Int } = std::types.
{ sum, map } = std::prelude.
square(x: Int) = x * x.
result = sum(map(square, [1, 2, 3])).
```

`src::metrics` resolves a sibling and `project::prelude` starts at the
project root. `packages::policy` selects a dependency alias in `package.ebo`.
Use `ebo fetch` to acquire and pin it. [Atlas](integration/atlas/README.md)
includes a vendored package and a `package.lock.ebo` for offline replay.

[Two patterns](examples/queries/witnesses.ebo) ask whether the same reviewer
covers two topics. Keep `?w` public until after the join to require one shared
work. Project it away on each side to allow independent choices.

```text
onTopic(t) = pattern(?r, ?w) { ?w { author ?r; topic $t }. }.
same = project(onTopic(graphs) & onTopic(logic), ?r).
separate = project(onTopic(graphs), ?r) & project(onTopic(logic), ?r).
```

In the example pool, Bo and Cy qualify for `same`. Di and Eli also qualify
for `separate`. The [shortlist](examples/queries/shortlist.ebo) imports a
[pattern library](examples/queries/library.ebo) and returns Bo and Eli.
`whyNot` explains Cy's single distinct paper and Di's conflict with Ada.

Use `link` to inspect dependencies, `doc` to print Markdown or
`run --select Fellow examples/names/cycle-a.ebo` to force one export.
All three accept `--json`. Network access defaults to off. Read the
[package guide](docs/packages.md) for dependencies and pins, and the
[M3 guide](docs/modules.md) for cycles, pattern algebra and evidence.

## Types, inference and validation

[Inference](examples/reasoning/inference.ebo) starts with `lab employs bo`.
An inverse property gives `bo employer lab`. A domain and subclass establish
that Bo is a Researcher. `why` shows the premises for each step.

```text
staff = pattern(?who: Researcher, ?where: Organization) {
    ?who employer ?where.
    ?who: Researcher.
}.
ctx = snapshot(g, infer: owlRL).
after = match(ctx, staff).
why(after, who: bo, where: lab).
```

The body filters candidates. The signature checks each returned row.
`typecheck` checks linked declarations and calls without loading graph data.
`run` retains inspection results when a promise is unresolved. Add
`--checked` to require all evaluated promises and explicit validations
before printing results.

[Targets](examples/reasoning/targets.ebo) validates a raw graph and its
RDFS closure. The range declaration adds a target for whom email is missing.
[Reports](examples/reasoning/reports.ebo) queries a report as RDF.
See the [M4 guide](docs/reasoning.md) for the supported rule and constraint
tables, explanation format, diagnostics and limits.

## Reduction and exact solving

```text
Square = pattern(?x: Int, ?y: Int) { ?y == ?x * ?x. }.
forward = solve(Square & (?x == 3)).
backward = solve(Square & (?y == 9)).
```

[Run this relation](examples/math/constraints.ebo) in either direction.
The forward request gives `(3, 9)`. The backward request gives `(-3, 9)`
and `(3, 9)`. Each explicit answer is checked against the original goal.

[Reduce](examples/math/reduction.ebo) a shared expression in stages.
[Inspect](examples/compiler/guarded.ebo) the assumptions of a rewrite.
[Retry](examples/math/search.ebo) a finite search with a larger budget.
An incomplete search retains the problem and reports why it stopped.
See the [M5 guide](docs/solving.md) for statuses, certificates, limits and
the distinction between `fixpoint(step)` and all solutions of a recursive equation.

## Exchange and incremental queries

Run `target/debug/ebo run --json examples/queries/live.ebo`. The first
correction removes a witness. Only the second removes Bo's first work
from the results. Every step checks against a clean rebuild.
Try `target/debug/ebo exchange inspect examples/data/program.ebo` to read
a function without invoking it. The [M6 guide](docs/exchange.md) covers
explicit execution, the portable RDF vocabulary and the local store.

## Linear algebra and planning

Run `target/debug/ebo run --checked examples/math/contraction.ebo`.
Bo and Cy each cover two topics. Counting distinct works gives Bo two
and Cy one. `target/debug/ebo run --json examples/compiler/plans.ebo`
compares the legal CPU kernels. The [M7 guide](docs/planning.md) explains
which observations each plan preserves and how the numerical checks work.

## Neural messages

```sh
target/debug/ebo run --checked --model examples/neural/scorer.json \
    --allow-backward https://example.org/review/backward7 examples/neural/messages.ebo
target/debug/ebo neural exchange examples/neural/scorer.json examples/neural/frame.ebo \
    --compact --allow-backward https://example.org/review/backward7 \
    --incoming examples/neural/incoming.json
target/debug/ebo neural attention examples/neural/pool.json
```

The [source program](examples/neural/messages.ebo) returns scores and
keyed gradients. The exchange runs the scorer in a separate process and
checks the result against direct evaluation. The [M8 guide](docs/neural.md)
covers the binary format, explicit grants, proposals and numerical limits.

## Interactive views

```sh
target/debug/ebo run --checked examples/ui/assignment.ebo
target/debug/ebo ui --html replay examples/queries/live.ebo history \
    https://example.org/review/bo https://example.org/review/b1 > target/witnesses.html
```

Open `target/witnesses.html` to follow Bo's evidence. The first change
removes a witness and preserves selection. The next removes the row.
The [M9 guide](docs/interactive.md) explains local ranking, scriptable
actions, approvals and durable receipts.

## Checked discovery

```sh
target/debug/ebo run --checked --select separated examples/compiler/observations.ebo
target/debug/ebo run --checked --select observed examples/compiler/contract.ebo
target/debug/ebo run --checked --select summary examples/neural/attention.ebo
```

The first example finds an assertion deletion that separates two identical
OWL closures. The second asks how many facts a reviewer query needs to
read. The third searches for a mergeable attention message. See the
[M10 guide](docs/checked-discovery.md) for the grammar, search limits,
evidence, reference fallbacks and read-only comparison with TransDisco.

## Live eligibility

```sh
bin=target/debug/ebo
model=examples/ui/ranker.json
$bin run --checked --select history --live-ranker "$model" examples/ui/live.ebo
$bin ui --html replay examples/ui/live.ebo history --live-ranker "$model" \
  https://example.org/review/q https://example.org/review/bo > target/shortlist.html
```

Open `target/shortlist.html` to follow Bo through six revisions.
Removing one topic changes the explanation and score. Removing the
second leaves only one qualifying paper. A later employer change
introduces a conflict. Inspect the rejected keys as well as the ranked
shortlist. The [M11 guide](docs/live.md) includes the watched policy,
fresh comparisons and a script that rechecks pending actions at delivery.

## Executable plans

Run `target/release/ebo run --checked examples/compiler/execute.ebo`
to see how the required observation changes the reads. The [M12 guide](docs/execution.md)
covers replay, permissions, drift and a discovered attention reduction.

## Representation discovery

Run `target/release/ebo run --checked examples/compiler/retain.ebo`
to see why preserving six answers can require 256 mutable states. The
[M13 guide](docs/representation.md) includes byte costs and packed sets.

## Distributed execution

Use `target/release/ebo run --checked examples/compiler/distributed.ebo`
to inspect a three-worker placement. [Run the local processes](docs/distributed.md)
to interrupt a read, recover the remaining fragments and verify the result.

## Accelerator execution

Run the [combined policy](examples/compiler/pipeline.ebo) across
the query plan, stored index, worker placement and live view. Compare it
with the [training example](examples/neural/device.ebo), which scores
a graph, computes gradients and produces an immutable model update.

```sh
cargo build --release --locked
target/release/ebo run --checked --live-ranker examples/ui/ranker.json \
  --device auto examples/compiler/pipeline.ebo
target/release/ebo run --checked --model examples/neural/scorer.json \
  --allow-backward https://example.org/review/backward7 \
  --device auto examples/neural/fit.ebo
```

Use `--device metal` on macOS to require GPU execution for these
operations. The [M15 guide](docs/accelerator.md) covers receipts, scope,
the independent CPU check and the browser replay.

## Independent proof replay

```sh
target/debug/ebo proof issue examples/review.ebo | target/debug/ebo proof verify examples/review.ebo -
```

A verifier reloads the request and raw assertions, reconstructs each binding
and checks the selected row using a dependency-free Horn kernel. See the
[certificate format and trust boundary](docs/proofs.md).

## Rules and evidence

[Declare rules, derive a closure and query proofs as RDF](docs/logic.md).
Run `target/debug/ebo run --checked examples/logic/rules.ebo` for the
seven reviewer pairs and two supports for the selected answer.

## Self-hosted analysis

[Run Ebo-written RDFS and scalar typing rules](docs/self-hosting.md).
`target/debug/ebo typecheck --self-hosted --json examples/logic/scalar.ebo`
infers Bool without executing the input program.

## Verified rule discovery

[Mine and check reusable shortcuts](docs/rule-discovery.md) with
`target/debug/ebo run --checked examples/logic/discovery.ebo`.
Every accepted shortcut expands to a proof in the original theory.

## Verified scalar compiler

[Compile with Ebo rules](docs/verified-compiler.md) and independently
verify the instructions and proof before executing them.

```sh
cargo build --locked --workspace
target/debug/ebo compile examples/logic/scalar.ebo | target/debug/ebo-verify examples/logic/scalar.ebo - --run
```

The example returns `true` after checking 31 proof steps. Omit `--run` for
verification alone. [Inspect the generated graph](examples/logic/emit.ebo)
from an ordinary program.

## Lossless datasets

[The main data example](examples/data.ebo) contains 22 default triples, five
in `shapes`, an empty graph named `pending` and six blank nodes. Try the
[identity, reification and collection examples](examples/README.md#data-only-files)
with the same commands.

- `roundtrip` rebuilds the dataset, reads it again and checks equality up to a single
  renaming of blank nodes. It then writes the original bytes reconstructed from
  the syntax tree. Add `--check` for the counts alone.
- `export` regenerates Ebo using full IRIs and explicit list cells. Select a
  standard format with `--format trig|nquads|turtle|ntriples`. The command
  refuses a target that would lose information, including an empty graph.
- `fmt` writes a formatted document with the same tokens and comments.
  `fmt --check` exits with status 1 when the source would change.

All three commands take a path or `-` and write to stdout. See the
[data profile](docs/data.md) for the identity rules, interchange matrix,
version selection, Rust API and diagnostics.

## Editor support

Use the [VS Code extension](editors/vscode/README.md) or point an editor's
language server command at `target/debug/ebo` with the
argument `lsp` for `.ebo` files. The server communicates over stdio and
uses full-document synchronization, UTF-16 positions, syntax and lint
diagnostics, document symbols and formatting. Open a library and its client
together for scoped completion, definitions, references and rename. Semantic
requests see only open buffers and never fetch imports. Hovers show types
and deferred checks. [Opt in](editors/vscode/README.md#inspect-graph-evidence)
for inferred types, validation, watch updates, rejection reasons and links to proof sources.

Try an editor recovery case. The command reports the error, prints `kept` on
line two and exits with status 1.

```sh
printf 'broken = .\nkept = 42.\n' | cargo run --locked -- symbols -
```

## Check the frontend against the grammar

Run from this repository with Python 3.12 and uv.

```sh
uv run --locked python grammar.py examples/data.ebo --start dataset
uv run --locked python grammar.py examples/review.ebo --tree
echo 'solve((?x in Int) & (?x ^ 2 == 9))' | uv run --locked python grammar.py --start expression --tree -
uv run --locked python -m unittest -v
cargo test --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --locked
uv run --locked python compare_parsers.py target/debug/ebo
```

[ebo.lark](ebo.lark) is the machine-readable grammar. [grammar.py](grammar.py)
builds a strict LALR parser with a shared lexer and checks the restrictions on
binders described below. Import `parse(source, start="program")` to obtain a tree.
Use [test_grammar.py](test_grammar.py) and [syntax-cases.tsv](syntax-cases.tsv)
to reproduce the syntax checks. The comparison script runs every distinct
source and entry point seen by the reference tests through the Rust CLI.
It checks acceptance and verifies that formatting every accepted input keeps
the reference tree and reaches a stable result in one pass. Rust tests also
exercise precedence, exact text round trips, recovery, diagnostics and cache invalidation.

| Entry | Accepts |
| --- | --- |
| `dataset` | Namespace declarations, ground facts, named graphs including empty graphs |
| `program` | Dataset statements, imports, immutable definitions and expression statements |
| `expression` | One expression without a final period |

## First program

[examples/review.ebo](examples/review.ebo) reads [review.ttl](examples/review.ttl).
Run it with `cargo run --locked -- run examples/review.ebo`.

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

The CLI prints seven distinct pairs from nine complete bindings. The two
occurrences of `?t` have to agree. For Bo and b1, both graphs and logic
satisfy that constraint. The explanation starts with the graphs witness.

```text
why(?r = bo, ?w = b1) · 2 witnesses
  1  ?t = graphs
     #2  q optedIn bo.
     #6  q topic graphs.
     bo: Researcher.  (by subclass)
       #10  bo: Fellow.
       #1  Fellow rdfs::subClassOf Researcher.
     #18  b1 author bo.
     #19  b1 topic graphs.
```

The numbers are one-based assertion ordinals in this load of the Turtle
file. The trace abbreviates the standard subclass predicate as
`rdfs::subClassOf`. Each witness includes one grounded path per condition. Change the
last line to `why(rows, w: c1, r: cy).` to see a direct Researcher assertion.
Removing one topic from b1 leaves a single witness for Bo and b1. Removing
both drops that pair and retains Bo and b2.

### What runs in M1

- Declare concrete vocabularies, use simple immutable bindings and end with
  one `why` call on a `match` result. Supply exactly one named IRI per output.
  All definitions are checked before the one selected dependency is opened.
- `load` takes a quoted local path relative to the resolved program directory.
  The CLI confines reads to this directory or the nearest declared
  [project root](docs/modules.md#where-sources-come-from). Absolute paths,
  URLs and symlink escapes fail. Use trusted local projects. The library
  lets a host authorize an exact resource or supply bytes directly.
- Supply one Turtle graph of IRI triples. Use absolute IRIs or an explicit
  Turtle base. Duplicate assertions retain separate origins. Blank nodes,
  literals, imports and general expression evaluation are outside M1.
- `infer: none` uses assertions. `infer: subclass` also follows subclass
  edges for type membership. A pattern body accepts positive triples with
  fixed predicates, class headers and fields. Each row is a distinct
  projection in signature order. An output hint checks each projected row.
- `--json` prints full IRIs in `columns`-ordered `keys` and the `selected`
  tuple. The selected row's `witnesses` include all variable bindings in
  `terms` and assertion triples in `paths`, in source condition order.
  Proof replay checks each path against this snapshot before printing.

| Exit | Meaning |
| --- | --- |
| 0 | Successful query, including zero matches. A missing selection produces empty witnesses and a diagnostic on stderr. |
| 1 | Syntax, resolution or Turtle error. An unmet output hint also exits 1 and preserves inspection results with an extra `unproven` array in JSON. |
| 2 | Usage or I/O failure, denied dependency or internal execution error. |

### Compare against the reference

The [conformance suite](conformance/README.md) includes a test-only Python
model of this example. It reads a fixed host-provided dependency and prints
the projected keys and Bo's full witness paths as JSON. Its dependencies are
optional. Run these commands from the Ebo checkout.

```sh
cargo build --locked
cargo build --locked --release
cargo build --locked -p ebo-code
uv run --locked python -m conformance.compare_compiler target/debug/ebo target/debug/ebo-verify
uv run --locked --group conformance python -m conformance.request
uv run --locked --group conformance python -m conformance.compare_datasets target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_evaluator target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_modules target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_reasoning target/debug/ebo
uv run --locked python -m conformance.compare_solving target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_exchange target/debug/ebo
uv run --locked python -m conformance.compare_planning target/debug/ebo
uv run --locked python -m conformance.compare_neural target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_interactive target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_discovery target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_live target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_execution target/release/ebo
uv run --locked --group conformance python -m conformance.compare_representation target/release/ebo
uv run --locked --group conformance python -m conformance.compare_distributed target/release/ebo
uv run --locked --group conformance python -m conformance.compare_device target/release/ebo
uv run --locked --group conformance python -m unittest discover -s conformance -p 'check_*.py'
```

Compare the [expected bindings](conformance/review.tsv) with the
[Rust build contract](docs/foundations.md). The [discovery study](docs/discovery.md)
explores which connections and summaries the compiler can derive.

## Data and code

The remaining examples illustrate the wider grammar. Use `check` to parse them.

```text
:: = <https://example.org/review/>.
ex:: = <https://example.org/>.
rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
people:: = <https://example.org/people/>.
rules = src::rules.
remote = src::<https://example.org/people.ebo>.

ex::bo: people::Researcher.
ex::bo employer lab.
ex::bo { home _:a; office _:a; trip [lab, west, lab]; badge {} }.
_:a: Address { city "თბილისი"@ka }.
claim { rdf::reifies <<(ex::bo employer lab)>>; source feed }.
graph incoming { ex::bo: Reviewer. }.
proposed = graph { ex::bo: Reviewer. }.
```

- Top-level facts belong to the default graph. A named graph statement
  preserves the graph name, even with an empty body. A graph expression
  constructs a value. Only the program entry admits definitions and imports.
- A namespace provides IRI spelling. An import names a module dependency.
  Linking, permissions and name resolution are separate from parsing.
- In RDF object position, braces denote a fresh blank node. An explicit
  label shares a blank node within a dataset. A short triple can use a label,
  but an inline blank node needs a record, as in `bo { employer { name "Lab" } }.`
  This makes a missing colon in `bo: Researcher { employer lab }.` a syntax error.
- Brackets preserve order and repeats. They denote an RDF collection in data
  and a list in an expression. A triple term in `<<(s p o)>>` describes a triple.
  Asserting its enclosing statement alone does not assert the described triple.
- Commas in a class header assert every class. Use an expression to form a union
  or an intersection. `Fellow <: Researcher.` is a subtype proposition.
  Use `Fellow rdfs::subClassOf Researcher.` to write the RDF fact.

## Names are values

Browse the [standard library](https://lyxsus.github.io/ebo/std.html) to see every namespace and copy imports. The [checkout example](examples/shop/checkout.ebo) uses a [prelude](examples/shop/prelude.ebo) to re-export selected names from a [shipping policy](examples/shop/shipping.ebo).

```text
:: = <https://example.org/review/>.
org:: = <https://example.org/org/>.
...std::types::{Float32}.
...std::math::{vec}.
...std::tensor::{linearAlgebra}.
people = src::people.
personClass = people::Researcher.
math = linearAlgebra(Float32).

bo: <https://example.org/people/Researcher> { employer org::lab }.
features = vec([3, 4]).
score = math::norm(features).
calculate(math, x, y) = math::add(x, y).
select(ns, key) = ns::(key).
invert(A) = std::math::linear::inverse(A).
```

The [namespace examples](examples/names/overview.ebo) separate three ideas.

| Spelling | Meaning |
| --- | --- |
| `:: = <urn:r:>.` | Bind the default vocabulary. `::bo` explicitly selects the default even if a local definition shadows `bo`. |
| `org:: = <urn:o:>.` | Concrete vocabulary declaration. In code this abbreviates `org = vocabulary(<urn:o:>).` |
| `base = <urn:o:>.` | Bind an ordinary IRI value. No implicit conversion or network access. |
| `people = src::people.` | Bind a sibling module. Select its public members by name. |
| `ns::lab` and `ns::(key)` | Look up the literal name lab or evaluate the key first. |
| `::` | Refer to the default vocabulary value in code. |

The data entry accepts concrete IRI declarations and static names. Imports,
dynamic lookup and computed vocabulary bindings require a program. The checker
also accepts the 0.1 spellings `namespace org "urn:o:".`, `import "./people.ebo" as people.`
and `import {A, B} from "./people.ebo".` for compatibility.

**Token boundaries.** Keep a static path together. `a::b::c` is one qualified
reference. `a ::b ::c.` is a triple with two explicitly default-qualified terms.
Use `bo: ::Person.` with a space to keep the class colon distinct. Whitespace
around declaration punctuation and between complete tokens is insignificant.

**Linking contract.** A namespace relates local names to typed
values and their origins. A vocabulary constructs IRIs by exact concatenation,
without inserting a slash or hash. A closed module must report missing exports.
With no explicit default, RDF names use the logical resource IRI without
its fragment, followed by `#`. A standalone file uses its absolute file URL,
which changes on relocation and can expose private paths. Set an explicit
vocabulary or a [package base](integration/identity/package.ebo) for shared data.
Asserted local RDF names are public module members. Ordinary explicit-module
bindings still need `pub`. Re-exporting preserves the original term. Merge identical
bindings while retaining origins, and report competing values at unique lookup.
Import order and OWL equivalence cannot resolve an RDF term collision.

The [linker](docs/packages.md) resolves static dependencies, forwarding
and cycles. To traverse RDF edges, bind the graph explicitly. For example,
`self[::bo]::employer` retains the RDF keys and [path evidence](docs/paths.md).
[Records](docs/structures.md) and modules use `::` for member selection.

## Expressions and types

```text
age: Int = 21.
square(x: Int): Int = x * x.
Square(x, y) = y == square(x).
AtLeast(n)(x) = x >= n.
Employed = Researcher & { employer: Company+; email: String? }.
about(t: Topic) = pattern(?r: Researcher, ?w) {
    ?w { author ?r; topic $t }.
}.
law = forall(Int, x => x + 0 == x).
weights = solve((M @ ?w) == target).
```

- `=` defines a local name. `==` compares expressions. No leading keyword is
  required. Parsing `square(?x) = 9.` produces a diagnostic suggesting `==`.
- In a fact, `bo: Researcher.` asserts a class. A colon on a definition or a
  parameter introduces a type expression. Inside a pattern, `?r: Researcher.`
  requests membership evidence. An output hint has a separate proof obligation.
  The [output policy](docs/foundations.md#one-expression-language-different-questions)
  keeps candidates visible during inspection and requires evidence before
  returning a fully checked result.
- `?x` is a logical variable. `$t` captures a lexical value inside a pattern.
  A pattern signature lists its projected variables. Other witnesses stay local.
- In an expression, a structural type uses `{ property: Type }`. The proposed
  value counts are exactly one by default, zero or one with `?`, zero or more
  with `*`, and one or more with `+`. Group a compound field type with parentheses.
  The grammar checks spelling only. [data.ebo](examples/data.ebo) also shows
  a SHACL shape expressed directly as RDF.
- Call arguments may have labels. Definitions use the same surface form as
  calls. A second syntax check requires a local head and distinct bare or
  annotated parameters across the parameter groups. It rejects duplicate
  definitions, duplicate pattern outputs and captures outside a pattern.

### Precedence from tightest to loosest

| Syntax | Grouping |
| --- | --- |
| `f(x)(y)`, `a[i]`, `v::{x, y}` | Calls, indices and selectors, left |
| `^` | Power, right. `-x^2` means `-(x^2)` |
| `!`, unary `+`, unary `-` | Prefix |
| `*`, `/`, `@` | Left, including matrix contraction and binary relationship composition |
| `+`, `-` | Left |
| `..` | One interval |
| `==`, `!=`, `<`, `<=`, `>`, `>=`, `<:`, `in` | No comparison chains |
| `&` | Left |
| `\|` | Left |
| `implies` | Right |
| `->` | Function type, right |
| `x => body` | One-argument lambda, right |

Write `(A & B) == A` for inclusion by intersection. `A & B == A` compares B
with A first. Use `implies` for implication and reserve `=>` for lambdas.

### Lexical rules and limits

Names use Unicode word characters and cannot begin with a decimal digit.
The reserved unqualified words are `namespace`, `import`, `as`, `from`, `graph`,
`pattern`, `in`, `implies`, `true` and `false`. Use a qualified name or an
absolute IRI for other spellings. `pub` and `shape` are contextual.
`#` starts a line comment outside tokens.
Strings use double quotes and JSON-style escapes. Language tags attach directly
as in `"Bo"@en`. For matrix multiplication following a string, separate `@`
from the string with whitespace. A decimal point requires a digit on each side.

Executable queries and [datasets](docs/data.md) share absolute IRI
validation and concrete vocabulary expansion. [Modules](docs/modules.md)
and [reasoning](docs/reasoning.md) have separate execution boundaries.
A syntactically valid edit can change meaning.
Replacing the comma in `bo: A, B { p v }.` with a period creates two legal
statements.

[Inspect a program as RDF](https://lyxsus.github.io/ebo/verified-compiler.html#inspect-a-program-as-rdf) or [replay an integer polynomial proof locally](integration/reflection/README.md).
