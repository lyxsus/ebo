# Follow one program through Ebo

Type `bo employer lab.` into an editor. Even before you finish the line, Ebo can show you what is missing. Once you start asking questions about Bo, it needs more information. Which namespace gives `bo` its identity? Which graph should the query use? Does it include inferred facts?

## One file, several readers

| When you… | What Ebo needs |
| --- | --- |
| Edit or format | A lossless syntax tree, including comments, whitespace and incomplete expressions. |
| Follow a definition | Resolved names, module identities, imports and source locations. |
| Ask for a type | Static analysis and a list of checks that still depend on values. |
| Evaluate a query | A snapshot, an inference profile and the variable bindings shared between patterns. |
| Ask why | The assertions and derivations behind the chosen answer. |
| Check an artifact | The original source or claim, the applicable rules and an independent checker. |

Open [the reviewer example](playground.html#review). Remove `logic` from b1 in **Project files**. The answer count stays at seven. The witness count falls from nine to eight. A client that only remembered the visible rows would miss that change. [Trace the update](exchange.html) to see what a live view needs to remember.

## Three different boundaries

**Reading.** The editor uses open documents to resolve names. It can report a misspelled import without evaluating the imported program. The [language server](install.html#connect-an-editor) shares the Rust frontend with the command line.

**Running.** A host supplies files, graph access and model inputs. The playground runs Rust compiled to WebAssembly with an in-memory project. The native CLI can also keep journals, open real checkpoints and dispatch selected calculations to [Metal](accelerator.html).

**Checking.** A producer can search for rules or compile a program. The [proof checker](proofs.html) and [scalar verifier](verified-compiler.html) each accept a much smaller set of claims. A successful check establishes what that particular certificate says.

## Where the newer pieces fit

[Binary values](binary.html) give numerical data a shape and a byte interpretation. [Skills](skills.html) bundle a small executable contract and its evidence. [Representation discovery](packing.html) can replace a finite controller with packed tables, subject to replay. [Transformer programs](transformers.html) use dense tensors with a separate checkpoint host. The numerical and exact paths need different checks.

## Profile integer expressions

```sh
ebo inspect profile integration/general/cost.ebo quote '[[3,2],[10,4]]'
```

[The quote function](https://github.com/lyxsus/ebo/blob/main/integration/general/cost.ebo) repeats a subtotal. The register backend shares identical pure instructions and folds constant arithmetic. Each input row is checked independently against the original evaluator. Unsupported expressions follow the evaluator path. Integers outside signed 64-bit range stop execution. `executionNs` measures register execution only, excluding linking, lowering, I/O and reference checks. The instruction list is diagnostic data, separate from the proof-checked scalar compiler.

## Execute expression bytecode

```sh
ebo inspect vm integration/general/closures.ebo fee '[2,[1,3,5]]' --trace
```

[The closure](https://github.com/lyxsus/ebo/blob/main/integration/general/closures.ebo) captures an offset, producing 3, 5 and 7. The VM compiles expressions as needed and reuses their code within an invocation. Branch instructions skip unselected arms. Calls use Ebo's checked call machinery. Specialized operations, contracts and delegated syntax continue through the evaluator. The CLI verifies each portable result independently before printing.

`allocatedSlotBytes` counts requested slot capacity growth and list slots allocated by the VM. It excludes values' internal buffers and native allocations. `peakFrameSlots` is the largest individual operand stack. Optional traces include source ranges, program counters, opcodes and stack kinds for up to 10,000 steps.
