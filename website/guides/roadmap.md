# What works today?

Ebo has working implementations through **M23**. These numbers describe the order in which features were built. They are useful when reading a commit or a test. You can start with whichever question interests you.

## Read a graph and ask a question

| Milestone | Try it | Current scope |
| --- | --- | --- |
| M1 | [Explain a match](review.html) | Named witnesses for a typed local query. |
| M2 | [Round-trip a dataset](data.html) | Source preservation and RDF exchange are separate operations. |
| M3 | [Combine patterns](patterns.html) and [link modules](modules.html) | Shared variables, explicit names and finite evaluation. |
| M4 | [Infer a type](reasoning.html) and [validate a shape](validation.html) | Selected RDFS, OWL and SHACL rules. |
| M5 | [Leave a question open](solving.html) | Exact fragments, finite search and residual expressions. |

## Respond to change

| Milestone | Try it | Current scope |
| --- | --- | --- |
| M6 | [Watch a revision](exchange.html) | Local journals and incremental queries. |
| M7 | [Align a matrix by key](planning.html) | Checked finite contractions and cost estimates. |
| M8 | [Send a neural message](neural.html) | Local scoring, first derivatives and disjoint attention pools. |
| M9 | [Preview an action](interactive.html) | A scripted host and stable view keys. |
| M10 | [Discover a summary](checked-discovery.html) | Small consumers with explicitly permitted edits. |
| M11 | [Rank a live shortlist](live.html) | Eligibility, explanations and revision checks. |

## Change how a program runs

| Milestone | Try it | Current scope |
| --- | --- | --- |
| M12 | [Execute a plan](execution.html) | Finite inputs and a reference fallback. |
| M13 | [Choose an index](representation.html) | Compare representations for a declared workload. |
| M14 | [Distribute a query](distributed.html) | Local workers with controlled reads. |
| M15 | [Compare devices](accelerator.html) | Selected CPU and Metal operations. |
| M16 | [Replay a proof](proofs.html) | Small, explicit checking rules. |
| M17 | [Express a rule](logic.html) | Positive clauses and inspectable evidence. |
| M18 | [Analyze Ebo in Ebo](self-hosting.html) | Selected RDFS and scalar type rules. |
| M19 | [Propose a shortcut](rule-discovery.html) | Checked specializations within declared templates. |
| M20 | [Compile and verify](verified-compiler.html) | A bounded scalar language and a separate verifier. |

## Package and inspect a computation

1. **M21** gives [bytes and tensors](binary.html) explicit widths, shapes and checked views. [Pack four pixels](playground.html#binary/tensors.ebo).
2. **M22** packages a [skill](skills.html) with its reference code and resources. [Replay the controller](playground.html#skill) with a caller-supplied operation bank.
3. **M23** finds [packed tables and composed gathers](packing.html). Compare 32 bytes of factorized tables with the 544-byte option that precomputes routes. The budget and reuse forecast affect the choice.

## Run a decoder

Recent [Transformer work](transformers.html) adds greedy generation, cached attention, weight-only Int8 projections, seeded sampling and inspectable execution plans. The browser supplies tiny untrained models. Native generation can use compatible local GPT-2 and Qwen3 checkpoints. Start with [a repeating sequence](playground.html#transformers/greedy.ebo) before loading any weights.

The [research chapters](foundations.html) explore broader ideas. A finite result or proposed extension there may have a narrower executable counterpart. The milestone details below link to the implementation and its tests.
