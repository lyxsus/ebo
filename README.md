# Ebo

**White-box neurosemantic computation.**

*A graph-native language for reasoning, learning and verification.*

Ebo brings RDF graphs, functional and declarative programs, logic, constraints,
and differentiable computation into one language. Supported calculations can
retain their evidence, be inspected as graphs, and be checked independently.
[Explore the language profile and its current limits](https://lyxsus.github.io/ebo/overview.html#language-profile).

Ask Ebo a question and you can ask why it gave that answer. This one looks for
reviewers who wrote papers on the topics you need. `match` finds them and `why`
shows the facts behind one row.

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

**[Run this query in the playground](https://lyxsus.github.io/ebo/playground.html#review).**
Open **Walkthrough** and choose **Apply edit and run**. Paper b1 loses its
logic topic. All seven pairs still match. Can you see why?

## Try Ebo

These three experiments run in your browser. Use **Reset** to undo your changes.

| Experiment | Change one thing | What to look for |
| --- | --- | --- |
| [Explain a match](https://lyxsus.github.io/ebo/playground.html#review) | Remove the logic topic from b1. | Bo and b1 still match on graphs. Their two explanations become one. |
| [Edit a program as RDF](https://lyxsus.github.io/ebo/playground.html#logic/rebuild.ebo) | Change the first `op "mul"` to `op "add"` and run. | The rebuilt program computes 4 + 4 instead of 4 × 4. The answer changes from 16 to 8. |
| [Resume training](https://lyxsus.github.io/ebo/playground.html#training/fit.ebo) | In `iterate(restart, 4, update)`, change 4 to 1 and run. | The resumed run stops at step 5. Its checkpoint no longer matches the eight-step run, so the last value flips from `true` to `false`. |

The [classifier](docs/training.md) trains on four examples. The first two
values are validation losses on two other examples, before and after the
full eight steps (about 0.693 and 0.104). They stay fixed when you shorten
only the resumed run.

[Documentation](https://lyxsus.github.io/ebo/) · [Your first query](https://lyxsus.github.io/ebo/intro.html) · [Vision & Research](https://lyxsus.github.io/ebo/vision.html) · [Interactive experiments](https://lyxsus.github.io/ebo/labs.html)

Ebo is experimental and in alpha. The runtime, the finite controllers and the
scalar proof checker cover different parts of the language.
[Reproduce the results and see their limits](docs/research.md).

## Run locally

Already have a native build? [Verify its checksum and run a starter project](website/guides/install.md#install-a-native-archive)
without a Rust toolchain. The [packaging workflow](.github/workflows/installers.yml)
targets Linux and macOS. Public releases are a separate step.

Start with the [quickstart](https://lyxsus.github.io/ebo/quickstart.html) or run the review query from the repository root with Rust 1.97 or newer and a C compiler. Native packaging uses Rust 1.97.1.

```sh
cargo build --locked
target/debug/ebo run examples/review.ebo
```

You get seven reviewer and paper pairs, then the two reasons Bo and paper b1
match. [Read the program line by line](docs/language.md#first-program).

| Next | What you will see |
| --- | --- |
| [Complete programs](https://lyxsus.github.io/ebo/programs.html) | A café order, a repair dispatch and a supplier comparison you can edit |
| [Three local quickstarts](examples/quickstart/README.md) | Hello World, copying a file and serving a greeting |
| [Examples and counterexamples](examples/README.md) | Every example, with what to expect from each |
| [The language in one place](docs/language.md) | Notation, types, names, precedence and the main commands |
| [Reference for models](docs/model-reference.md) | One short document a model reads before writing Ebo: a primer and every builtin |
| [Grammar](docs/ebo.gbnf) | GBNF for constrained decoding: what it produces parses |
| [Atlas](integration/atlas/README.md) | A full project that trains a ranker, follows edits and resumes a missing input offline |

## Facts and questions

Data in Ebo is RDF. A question is a pattern you can name, combine and pass around.
Every answer keeps the facts and rules that support it.

- **Write facts.** [Datasets](docs/data.md) keep named graphs, quoted claims and exact spellings, and export to TriG, N-Quads or Turtle.
- **Ask questions.** Combine [patterns](docs/modules.md), follow [paths and relationships](docs/paths.md) and build [tables from graph data](docs/keyed-features.md) that mark what is unknown.
- **Infer and validate.** Choose [RDFS or OWL rules, check types and run SHACL shapes](docs/reasoning.md). Classes, shapes and typed views [share one identity](docs/unified-resources.md).
- **Follow changes.** [Edit a graph and see which answers and reasons changed](docs/exchange.md), then [keep a ranked shortlist current](docs/live.md).

## Rules, proofs and programs as data

Finding an answer and trusting it are separate steps. A small checker can replay
a proof without the code that found it.

- **Write rules.** [Derive facts and query their proofs as RDF](docs/logic.md), or [save the facts and proofs to one file](https://lyxsus.github.io/ebo/saving.html) with `ebo save`.
- **Check a result elsewhere.** [Send a certificate](docs/proofs.md) to another process, which replays it from the source.
- **Compile with proof.** [Verify 31 proof steps](docs/verified-compiler.md) before running nine scalar instructions. [Some of Ebo's own type rules](docs/self-hosting.md) are written in Ebo.
- **Find new rules.** [Discover shortcuts](docs/rule-discovery.md) and keep only those with a proof.
- **Treat a program as a graph.** [Quote, rebuild and compare programs](integration/reflection/README.md), or [package a skill](docs/skills.md) that others can check before use.

## Values, functions and exact math

- **Organize code.** Use [packages and preludes](docs/packages.md), [records and structural types](docs/structures.md) and the [standard library](https://lyxsus.github.io/ebo/std.html). [Build a checkout in three files](https://lyxsus.github.io/ebo/modules.html#price-a-cart-in-three-files).
- **Rely on types.** Use [closed alternatives](website/guides/syntax.md#closed-alternatives), [inferred types and checked recursive data](website/guides/functions.md#inspect-polymorphic-functions-and-validate-recursive-data).
- **Work with collections.** Try [comprehensions and persistent maps](website/guides/patterns.md#comprehensions-and-persistent-maps), [text, CSV and JSON](website/guides/std.md#a-source-library-for-small-collections) and [list algorithms](website/guides/functions.md#compute-shortest-paths).
- **Solve.** [Run an equation in either direction](docs/solving.md) and [plan exact linear algebra](docs/planning.md).

## Numbers, gradients and models

Two quantizers can return the same weights, yet one passes a gradient and the
other stops it. Ebo lets you state and test which behavior has to survive a
change in representation.

- **Compute.** Work with [bytes and tensors](docs/binary.md), [ordered keys and random streams](docs/order.md) and [numerical solvers](docs/numerical.md).
- **Differentiate.** Take [forward and reverse derivatives](docs/autodiff.md) and [higher ones](docs/higher.md), and [recompute activations to save memory](docs/higher.md#m35--activation-replay).
- **Train.** Fit [parameters with SGD or AdamW](docs/training.md) and [low-rank adapters](docs/adapters.md), compared with PyTorch.
- **Run models.** Use [GPT-2 and Qwen3 checkpoints](docs/transformers.md), [chat with one](docs/transformers.md#chat), [four-bit weights](docs/affine.md) and [sharded files](docs/affine.md#m32--local-sharded-models). See the [decoder benchmark](docs/decoder-benchmark.md).
- **Connect models and graphs.** [Exchange keyed scores and gradients](docs/neural.md), [search local documents for evidence](integration/investigation/README.md#m36--local-evidence-selection) and [branch an investigation](integration/investigation/README.md), with [larger activations](integration/investigation/README.md#m34--larger-activations) when needed.

## State, services and effects

An Ebo program asks for a read or proposes a change. The host decides what is
allowed, and can record and replay it.

- **Pause and resume.** [Answer typed questions from a program](docs/sessions.md) and replay the session, or [keep a longer process in a journal](website/guides/execution.md#resume-a-loan-review).
- **Store graphs.** [Commit, patch and restore revisions](website/guides/execution.md#versioned-rdf-database) and [let an Ebo function propose the next change](website/guides/execution.md#commit-an-ebo-decision-against-an-rdf-revision).
- **Keep every claim.** A [claims database written in Ebo](integration/polyview/README.md), storage included, settles conflicting sources, explains its answers and undoes changes.
- **Look back.** [Evaluate past revisions in parallel](website/guides/execution.md#watch-a-bounded-rdf-history-in-parallel) and [reuse compiled code across them](website/guides/execution.md#reuse-bytecode-across-snapshots).
- **Use an OpenAPI contract.** [Plan authenticated reads, paginated queries and guarded writes](packages/openapi/README.md), validate responses and [compare a live read with RDF](integration/openapi/README.md).
- **Serve.** Run an [HTTP server written in Ebo](docs/http-server.md) or a [local warehouse application](website/guides/execution.md#serve-a-local-inventory-application).
- **Inspect a rendered page.** [Read the DOM, fill a field and capture PNGs](packages/browser/README.md) with a granted Blood or Chromium session.
- **Reach outside.** [Query DBpedia](https://lyxsus.github.io/ebo/dbpedia.html), [read files and pages through grants](website/guides/execution.md#read-a-catalog-through-typed-providers) and [replay a feed offline](website/guides/execution.md#replay-a-feed-without-credentials).
- **Show and update.** [Inspect views and approve actions](docs/interactive.md), [keep keyed results current](website/guides/live.md#maintain-keyed-computations), [store local state](website/guides/live.md#local-transactional-inventory) and [stream ordered records](website/guides/execution.md#ordered-streams-and-explicit-replies).

## Choosing how work runs

Ebo can change the plan without changing the answer, and checks the fast path
against a reference.

- **Plan.** [Run and audit a query plan](docs/execution.md), [choose an index](docs/representation.md) and [pack lookup tables](docs/packing.md).
- **Use more hardware.** Run on [Metal and other devices](docs/accelerator.md), [contract relations on a device](website/guides/accelerator.md#contract-two-rdf-relations-on-a-device), [inside a function too](website/guides/execution.md#compose-accelerated-joins-inside-a-function), [on several CPU workers](docs/parallel.md) or [across local processes](docs/distributed.md). [Serve counts from Metal](integration/http/README.md) over HTTP, or [name a tune with several CPU and GPU workers](docs/tune-server.md).
- **Forget safely.** [Find the smallest summary](docs/checked-discovery.md) that still answers your question, [plan the cheapest observations](website/guides/execution.md#discover-an-adaptive-rdf-observation-plan) or [synthesize a finite controller](website/guides/execution.md#synthesize-a-finite-rdf-controller).
- **Keep it fast.** [Find the usual causes of a slow program](https://lyxsus.github.io/ebo/performance.html), with measured times and memory.
- **Look inside.** [Trace expression bytecode](website/guides/architecture.md#execute-expression-bytecode).

## Tools

The [command line guide](website/guides/cli.md) covers checking, formatting,
[testing, debugging and packaging](website/guides/cli.md#from-an-empty-directory-to-tested-code).
The [VS Code extension](editors/vscode/README.md) and other editors use the
language server, `ebo lsp`. The [launch board](integration/board/README.md) shows how to
package, publish and run a project natively or on WASI.

## The project

- [Architecture](docs/architecture.md) and [foundations](docs/foundations.md) explain the design. The [discovery](docs/discovery.md) and [composition](docs/composition.md) studies are research.
- [Roadmap](ROADMAP.md) describes current release priorities, acceptance criteria and research directions.
- [Contributing](CONTRIBUTING.md) has the build, test and release checks. [Neural CI](https://github.com/lyxsus/ebo/actions/workflows/neural.yml) runs the model tests.
- [Moving to Ebo](docs/migration.md) lists renamed functions and changed file formats.
- Ebo is source-available under the [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE), which reserves rights against Anthropic and its excluded parties. Independent user permissions are described in Section 2(c). Earlier grants and third-party licenses retain their terms.
