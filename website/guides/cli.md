# Command line

Use this page to choose the smallest command that answers your question. The examples run from the root of a [built checkout](install.html). Commands here use the native executable. Editable Ebo programs run in the browser.

Start with the [Quickstart](quickstart.html) for file I/O and an authenticated route. Use the [DBpedia guide](dbpedia.html) for a live RDF delivery decision or the [HTTP server guide](http-server.html) to run the separate `ebo-http` binary.

```sh
cargo run --locked -p ebo-cli --bin ebo-http -- --async 8080 32
```

Put `--async` before the port. This accepts 32 connections in total, with at most 16 active at once. Omit the flag to serve one at a time. See [concurrent connections](http-server.html#serve-connections-concurrently) for the limits. On a Metal-capable Mac, [serve RDF counts with Metal](http-server.html#serve-rdf-counts-with-metal) by adding `--metal` after `--async`.

## Read a source file

```sh
target/debug/ebo check examples/review.ebo
target/debug/ebo inspect symbols examples/review.ebo
target/debug/ebo fmt --check examples/review.ebo
```

`check` finds every problem Ebo can see without running the program: syntax, misspelled names, types and style. `inspect symbols` lists definitions with positions. `fmt --check` tells you whether formatting would change the source. Omit `--check` to print formatted source.

For one expression, pipe text to the parser. The dash means standard input. The tree shows how the operators group before any values are needed.

```sh
echo 'A @ B @ x + b' | target/debug/ebo inspect tree --start expression -
```

With `--json`, check the exit status and read both output streams. For a type
error such as `...std::prelude. a: Int = 1 - 2.5.`, `check --json` writes a
report with `ok: false` and a `diagnostics` array to standard output.
`run --json` writes the diagnostic to standard error. A missing final period
produces a syntax diagnostic on standard error with either command.

A diagnostic includes `code`, `file`, `line`, `column`, `endLine`, `endColumn`
and `message`. Lines and columns start at 1. Columns count characters.
When a correction is available, `fix` gives the range and replacement `text`.
The `bindings` array in a check report can also contain an `inferenceError`
when the checker cannot infer a type, even if `ok` is true.

## Edit one definition

```sh
ebo edit report.ebo list
ebo edit report.ebo show report::total
ebo edit report.ebo replace report::total 'total = count(rows)'
ebo edit report.ebo insert 'half = total / 2' --after report::total
ebo edit report.ebo delete old
ebo edit report.ebo rename total size
```

A definition's id is its path of names, so editing elsewhere in the file does not
change it. The rest of the file stays as it was. `rename` also changes the uses of
the name. A result that would not parse is not written; other errors are listed
in the reply, so that several edits can follow each other. `-` in place of the
source reads it from standard input.

## Follow dependencies and run

```sh
target/debug/ebo package link examples/queries/shortlist.ebo
target/debug/ebo doc examples/queries/library.ebo
target/debug/ebo check examples/reasoning/contracts.ebo
target/debug/ebo run examples/queries/shortlist.ebo
```

Use `package link` to diagnose a dependency and `doc` to inspect a module. `check` also counts the checks that depend on data and have to wait for the run. Add `--types` to list what it inferred for each definition, or `--syntax` to skip imports and types. `run` needs a file as the entry point so relative imports have a location.

| Flag on run | Use it when |
| --- | --- |
| `--offline` | Use local files and cached dependencies. |
| `--locked` | Reject stale or missing dependency pins. |
| `--explicit` | Require explicit standard names and public exports. Use `--legacy` for compatibility. |
| `--reference` | Compare selected plans with their direct CPU evaluation. |
| `--json` | Another tool needs structured output. |
| `--select answer` | You only want one binding and its dependencies. Other checks can be skipped. |
| `--checked` | An unmet required check must prevent release of a result. |
| `--model FILE` | Supply a scorer. A backward route requires a separate grant. |
| `--live-ranker FILE` | Rank eligible cards with a compatible model. |
| `--device auto\|cpu\|metal` | Auto (default) tries Metal, otherwise reports CPU fallback. CPU is explicit; Metal is strict. See [device receipts](accelerator.html). |
| `--allow-network` | Allow the native loader to resolve supported network dependencies. Only enable it for trusted projects. |

Run one named calculation and read the value 22, then run the entire file to see the proof obligations that sit beside it.

```sh
target/debug/ebo run --select answer examples/math/reduction.ebo
target/debug/ebo run examples/math/reduction.ebo
```

## Limit memory

Ebo stops a process that outgrows three quarters of the machine’s memory, or of the container’s share when that is smaller. The error is `M009`, usually at the expression that was running. Put a different size before the command, or set `EBO_MEMORY_LIMIT` for every command and for the editor. `none` removes the limit.

```sh
target/debug/ebo --memory-limit 512M run examples/queries/shortlist.ebo
EBO_MEMORY_LIMIT=8G target/debug/ebo run examples/queries/shortlist.ebo
```

Matrix products and sums give the same bits on every machine. Put `--fast-math` before the command to let them round and order their terms as is fastest, so they can differ in the last bits. Matrix products go to the machine's math library where one loads: Accelerate on macOS, and oneDNN on Linux (`apt-get install libdnnl3`). All others, such as `BF16` and `Int8` matrices, matrices at an offset in a file that is not a multiple of four, and `Float64` products on Linux, run on Ebo's own kernels with fused multiply-adds. `sum` and `mean` of a tensor add in several running totals. The flag goes after `--memory-limit`, `--tensor-cells` and `--gradient-cells`.

```sh
target/release/ebo --fast-math run program.ebo
```

Sizes end in K, M or G, or count bytes, from 16M up. The limit covers memory Ebo allocates itself. It leaves out Metal buffers, memory-mapped files and other programs Ebo starts. When Ebo starts another copy of itself, each copy gets the same limit. A single large operation can pass the limit before the next expression checks it. The process then exits at an eighth above the limit with the same code and no position.

If a program reaches the limit, narrow its largest `match` or keep fewer results alive. [Trace other problems](errors.html).

## Run an application offline

Run the [complete programs](programs.html) from the example directory. A selected result is usually shorter than the full trace.

```sh
target/debug/ebo run --offline --checked --select result examples/programs/invoice.ebo
target/debug/ebo run --offline --checked examples/programs/dispatch.ebo
target/debug/ebo run --offline --checked --select result examples/programs/calibrate.ebo
```

Use [package.ebo](packages.html) for multi-file projects. Run `ebo package fetch` to generate a lockfile, review it and use `--locked --offline` for replay. The browser can resolve local project files. External packages require the native CLI.

## Work with data only

```sh
target/debug/ebo check --start dataset examples/data.ebo
target/debug/ebo data roundtrip --check examples/data.ebo
target/debug/ebo data export --format trig examples/data.ebo
```

The first command restricts the syntax to data. The second checks source preservation. The last prints an RDF dataset in another notation. Pick the [right export](data.html#try-the-two-round-trips) before handing data to another system. These commands read source files. To keep the facts a program derives, use `ebo save` and [write them out with their proofs](saving.html).

## Check a certificate

```sh
target/debug/ebo proof issue examples/review.ebo | target/debug/ebo proof verify examples/review.ebo -
target/debug/ebo proof compile examples/logic/scalar.ebo | target/debug/ebo proof verify-code examples/logic/scalar.ebo - --run
```

The first pipeline checks evidence for a query. It also works on [larger programs](proofs.html#check-a-larger-program) with rules, inference, paths and counts. Add a name when a program has several `why` answers. The second checks a compiled scalar program against its source, then runs it. The source passed to the checker is an independent input. See [proof replay](proofs.html) and [verified compilation](verified-compiler.html) for their different scopes.

## Generate a sequence

Start with a self-contained model. It uses hand-picked weights and needs no downloads.

```sh
target/debug/ebo run --checked --select generated examples/transformers/greedy.ebo
```

Look for `[0, 1, 2, 3, 0, 1, 2, 3]`. For a local checkpoint, set `GPT` to its directory. Use a prompt if it includes a tokenizer, or pass a JSON list of token IDs.

```sh
target/debug/ebo model generate examples/transformers/gpt2.ebo "$GPT" --prompt "Hello" --steps 2
target/debug/ebo model generate examples/transformers/gpt2-cached.ebo "$GPT" '[42]' --steps 2 --kv-cache --plan
```

The second command includes operation counts in `plan.operations`. The separate `ebo proof plan` command below audits finite query plans. To see what the decoder combined, keep the model, prompt and step count fixed and change one flag.

```sh
target/debug/ebo model generate examples/transformers/gpt2.ebo "$GPT" '[42]' --steps 1 --plan
target/debug/ebo model generate examples/transformers/gpt2.ebo "$GPT" '[42]' --steps 1 --plan --no-fusion
```

Look for `masked-softmax` in the first report. With fusion disabled, the mask and softmax run separately, so the combined operation disappears. These counts describe execution choices. They don’t measure a speedup. [Compare generation options](transformers.html#bring-real-weights) before changing the device, sampling strategy or weight representation.

## Choose a specialist tool

| Command family | Purpose and worked example |
| --- | --- |
| `data extract` | [Read only the static RDF](packages.html) from a mixed source. |
| `add`, `package fetch` | [Declare and pin dependencies](packages.html). |
| `app session` | [Start, resume, replay or serve a program](sessions.html#resident-execution). |
| `model` | [Inspect or export inference parameters](training.html). |
| `data exchange` | [Inspect an expression or invoke it explicitly](exchange.html). |
| `db` | [Record revisions and watch a query](exchange.html#journal-and-recovery). |
| `app ui` | [Inspect cards or replay a local interaction](interactive.html). |
| `model neural` | [Pack a frame, compare scores or merge attention pools](neural.html). |
| `model tensor` | [Export or inspect dense numerical data](binary.html). |
| `model generate` | [Generate token IDs or text from a local checkpoint](transformers.html#generate-text-with-local-weights). |
| `chat` | [Talk to a model on your computer](transformers.html#talk-to-a-local-model). |
| `model quantize` | [Create a weight-only Int8 checkpoint](transformers.html#weight-only-int8). |
| `learn skill` | [Check a portable computation and its inputs](skills.html). |
| `learn skill discover`, `learn skill verify-plan` | [Compare controller layouts and verify a replacement](packing.html#discover-the-e183-controller-from-its-behavior). |
| `proof plan` | [Audit and replay a finite query plan](execution.html). |
| `app cluster` | [Audit placement and exercise local workers](distributed.html). |
| `lsp` | [Connect the language server to an editor](install.html#connect-an-editor). |

The groups are `db`, `data`, `package`, `app`, `model`, `learn`, `proof`, `inspect` and `device`. Run `ebo help` for the everyday commands, `ebo help db` for a group and `ebo help run` for one command with its flags. If you mistype a command or flag, Ebo names the closest one. Many commands moved into these groups recently. An old name such as `generate` prints its new one, and the [table of changed commands](https://github.com/lyxsus/ebo/blob/main/docs/migration.md#changed-commands) lists them all. If a command fails, keep the first diagnostic with its filename and position when [tracing the problem](errors.html).

## Read a local document and tokenize a question

Use the native CLI with a trusted local tokenizer directory. The document command prints the source SHA-256 and an array of extracted pages. Text, Markdown, HTML and JSON produce one page. PDFs need a text layer. HTML extraction selects headings through h3, paragraphs, list items and table cells. JSON flattens keys and values.

```sh
target/release/ebo model document chapter.pdf
target/release/ebo model tokenize "$MODEL" "Which clause applies?"
target/release/ebo model tokenize "$MODEL" "Which clause applies?" --chat
```

Raw encoding uses tokenizer.json without adding special tokens. The chat option renders the string template from tokenizer_config.json with one user message, generation enabled and thinking disabled. Both return the rendered text and token IDs. See [running a local investigation](transformers.html) for scoring.

## From an empty directory to tested code

```sh
ebo new receipts
cd receipts
ebo run --select answer
ebo check
ebo test
ebo doc
ebo inspect bench main.ebo square '[7]' 100
ebo repl
```

The [starter](https://github.com/lyxsus/ebo/blob/main/integration/general/starter.ebo) includes a tiny calculation and two tests. File-oriented code commands default to `main.ebo` when it exists. `ebo test [FILE]` discovers zero-argument functions with names starting in `test_` and requires each to return true. An empty suite fails. Benchmarks time checked calls after linking, including argument handling. Use `ebo inspect profile` for the register path.

In the REPL enter `rate = 3.` followed by `rate * 4` on a separate line. Terminate declarations with periods. Expressions have no final period. `:reset` clears the session and `:quit` exits. The REPL relinks local declarations and accepts portable results. It has no import handler.

## Carry a program to another machine

```sh
ebo package build integration/general/arithmetic.ebo arithmetic.json
ebo package invoke arithmetic.json double '[21]'
```

This produces a versioned source bundle for the Ebo runtime. It includes the linked Ebo sources below the entry directory and their import edges. The output must be a new file. Invocation uses only the bundled resolver. Binary weights and external RDF resources are excluded. Source code remains readable, including private helpers. Review it before distribution. Only run trusted bundles.

Add `--executable` to get [one file that also holds the runtime](execution.html#ship-a-program-as-one-file).

## Check finite integer properties

Run `ebo test integration/general/properties.ebo`. Each `property_` function receives integers from −32 through 32 in order of increasing absolute value, positive first on ties. The first failure prints the counterexample. A pass covers only those 65 inputs. Enter `:types` in the REPL to examine inferred types, outstanding obligations and host requirements without evaluating the bindings.

## Investigate a shopping cart

The checkout includes `integration/general/cart.ebo`. Its property says that crediting every line by one changes the total by the number of lines. From the repository root run

```sh
ebo test integration/general/cart.ebo
ebo inspect coverage integration/general/cart.ebo
ebo inspect debug integration/general/cart.ebo total '[[4,-1]]'
```

The test runner calls each `test_` function once. It tries 65 integers from zero out to ±32 for `property_` and 65 deterministic integer lists of up to 12 elements for `property_list_`. On a false list result, it deletes individual items and reduces magnitudes while the property stays false. Try replacing the last line with `pub property_list_short(xs) = count(xs) < 2.` in a copy. The reported counterexample should shrink to `[0,0]`. A passing sample leaves other inputs untested.

Coverage runs the suite through the expression VM. Look up `0:2` in `lineHits` to see instructions attributed to line two of the first entry in `sources`. Counts include returns. Delegated native work has no internal line coverage.

The debugger stops before the first instruction. Type `step` to execute one instruction, `stack` for operand kinds, `break 2` to stop on the next entry to line two in this module, `clear` to remove the breakpoint, `continue` to run or `quit` to abort. Continuing the example prints 3. Both commands use offline portable inputs.

Editors can ask `textDocument/prepareRename` for the UTF-16 range of a unique binding before showing a rename field. Keep affected modules open so rename can include their references.

## Inspect a package without executing it

`ebo doc FILE --rdf` emits the public interface as an Ebo dataset. Each exported name has its signature, its `#` comment and the digest of the file that defines it. Use ordinary `ebo doc FILE` for Markdown. `ebo doc std`, `ebo doc std::text` and `ebo doc std::text::replace` describe the standard library, and they work offline. [Programs can query the same facts](modules.html#document-a-module-and-query-the-answer). The language server also supports `textDocument/inlayHint`. It reports known types on unannotated top-level values and marks potential host calls in the requested UTF-16 range. These static hints use open documents and grant no authority.
