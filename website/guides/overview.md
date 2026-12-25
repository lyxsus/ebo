# Find your way through Ebo

You can start with a record, a question or a calculation. Ebo connects all three. A useful place to meet them is a decision you might have to explain to someone else.

## Language profile

Ebo is a high-level, graph-native, evidence-aware **neuro-symbolic programming
language**. Rather than defining a separate language for each kind of
computation, it gives facts, functions, rules, constraints and tensors
composable representations and explicit observation contracts.

| Dimension | Language design |
| --- | --- |
| Paradigms | Declarative, functional, relational, logic and constraint programming |
| Data model | Native RDF datasets and patterns alongside immutable values, structural records, tensors and binary data |
| Types | Structural contracts, type inference, parameterized types and checked obligations; unresolved runtime-dependent signatures are not assumed true |
| Evaluation | Expression-oriented definitions, lexical scope, demanded computation, lazy branches and explicit logical variables |
| Symbolic mathematics | Exact arithmetic, open expressions, partial reduction, finite fixed points and checked constraint solutions |
| Neural computation | Tensor algebra, forward and reverse automatic differentiation, training and model inference |
| Metaprogramming | Reflection, inert syntax and program representations, and partially self-hosted rules |
| Evidence | Source-linked explanations, witness alternatives, explicit unknowns, refutation and independent proof replay in supported profiles |
| State and effects | Immutable snapshots, change tracking, resumable sessions and explicit host permissions for observations and effects |
| Execution | Reference evaluation, checked scalar compilation, planning, automatic local scheduling and bounded accelerator/distributed profiles |

We call this **white-box neurosemantic computation**: semantic graphs and
trainable operators coexist in a compositional language, with inspectable inputs,
representations, operations, dependencies and available evidence. Results can
be independently checked where the runtime supports it; this does not imply
that every learned model's internal behavior is fully explainable.

The unifying idea is **evidence-aware computation**. A result can depend on
which source facts exist, which theory is selected, what observations are
permitted, and what a caller needs to preserve. A missing proof is not
automatically a false claim. A matching prediction does not imply a
matching derivative or proof. These are separate contracts.

Ebo is in alpha. It does not claim universal verification of arbitrary
programs, complete self-hosting, general distributed execution, or autonomous
learning by the language itself. See [the architecture](architecture.html),
[verified compilation](verified-compiler.html), [differentiation](autodiff.html)
and [Vision & Research](vision.html) for the implemented profiles and limits.

## If you have five minutes

Open the [Quickstart](quickstart.html) to run Hello World in your browser, copy a text file and serve a local greeting. To see how the language handles the HTTP request itself, follow the [HTTP server in Ebo](http-server.html).

Run [your first query](intro.html). A reader likes two topics. One book covers both. Should it appear twice? You can find out without installing anything or knowing RDF.

Prefer to start with code? [Seven complete programs](programs.html) take a job from inputs to an answer. Try a rental invoice, a repair schedule or a small model you can train in the browser.

## Choose a route

| I know… | Start here | Then try |
| --- | --- | --- |
| A little programming | [Facts and graphs](data.html) | [Find a match](patterns.html) |
| SQL | [Join on shared names](patterns.html) | [Keep the reason for a row](review.html) |
| RDF or SPARQL | [Query DBpedia and save a local graph](dbpedia.html) | [Read the notation](syntax.html), [compare inference profiles](reasoning.html) and [check shapes](validation.html) |
| Functional programming | [Values and functions](expressions.html) | [Run a relation backwards](solving.html) |
| Machine learning | [Align features](planning.html) | [Merge attention pools](neural.html) or [run a Transformer](transformers.html) |
| Compilers | [Check a proof](proofs.html) | [Compile with Ebo rules](verified-compiler.html) |

## Follow one decision all the way

Suppose you need two reviewers. Start with the [papers they wrote](patterns.html#one-paper-or-two). Then [count papers and check conflicts](review.html), [maintain the results](exchange.html), and [rank eligible people](live.html). Finally, ask [what the runtime can forget](checked-discovery.html) if another correction arrives tomorrow.

The same review dataset recurs throughout this route. The independent [data profile example](playground.html#data.ebo) deliberately gives Bo an extra employer for validation. Examples do not modify one another.

## Try the controller in three stages

1. [Bytes and tensors](binary.html) shows how four pixel values fit in one byte and why a file needs a shape.
2. [Executable skills](skills.html) follows the same storage rules into a controller. Inspect the first event, then [replay all 24](playground.html#skill).
3. [Representation discovery](packing.html) asks whether a smaller plan can reproduce every case. Try changing the forecast and the space budget independently.

## What runs where?

- **In this book** you can edit and run Ebo blocks. Each starts fresh. The [visual guide](visuals.html) uses the same runtime at site build time. **Edit in Ebo** opens the program for the diagram’s current settings.
- **In the [playground](playground.html)** you can also edit a dataset or imported file. The interpreter and language server run in WebAssembly in your browser. The examples use local, in-memory files.
- **On your machine** the [native tools](install.html) can read your projects, maintain journals, replay certificates and launch explicitly authorized workers.
- **In the [research chapters](foundations.html)** you’ll meet proposals and small experiments. Each chapter distinguishes implemented behavior from a question still being tested.

To find an import, browse the [standard library](std.html) or see [how modules export names](modules.html). For a symbol, try [syntax](syntax.html). For a term, try the [glossary](glossary.html). For the reasoning behind the design, start with [why facts have identities](why-data.html).
