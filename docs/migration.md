# Moving to Ebo

The [Ebo repository](https://github.com/lyxsus/ebo) retains the
history through [M20](https://github.com/lyxsus/ebo/commit/e319f7f49a55b250472b6b0b04d1b65b86547ce6).
That revision is the final checkpoint before the rename. The language
grammar and evaluation rules are unchanged. Names on disk and on the wire
have changed.

## Source and tools

- A standalone checkout can update its remote with
  `git remote set-url origin https://github.com/lyxsus/ebo.git`.
  TransDisco references the repository through the `ebo/` submodule.
- Use `.ebo` for programs, data and module filenames. Update import
  paths, manifest keys and command lines together. Use `ebo.json` at the
  project root. Recompute content pins for files whose bytes changed.
- Build `ebo` and `ebo-verify` with `cargo build --locked --workspace`.
  Workspace crates have the `ebo-` prefix and Rust imports use `ebo_`.
  The reference grammar is `ebo.lark`.
- The [VS Code extension](../editors/vscode/README.md) registers language
  ID `ebo`. Configure `ebo.serverPath` and `ebo.graphAccess` explicitly.
  The language server entry point is `ebo lsp`.

## Persisted data and peers

Preserve old journals, transcripts and proofs alongside their original
reader. A byte edit changes content identity and can invalidate every
later revision. Use the original reader to export an existing dataset,
then check the graph catalogue, lexical forms and blank-node sharing
before initializing a new store. Rebuilding from a snapshot starts new
history. Keep the old journal for provenance and receipts.

| Boundary | Ebo value | Action |
| --- | --- | --- |
| [Text data](data.md) | `ebo-data/0.2` | Check the dataset under the new profile |
| [Modules](modules.md) | `.ebo/cache/` | Refill only from trusted, pinned sources |
| [Journals](exchange.md) | `ebo-journal/1`, `ebo-journal/2` | Start a fresh store after a verified export |
| [Expression vocabulary](exchange.md) | `urn:ebo:expr:1:` | Re-emit from the trusted program |
| [Neural frames](neural.md) | `EBO-NN1`, `EBO-NR1` followed by LF | Upgrade both peers and regenerate packets |
| [Proofs](proofs.md) and [code](verified-compiler.md) | `ebo-proof/1`, `ebo-code/1` | Issue fresh certificates against the source and current policy |

Ebo does not rewrite user RDF identifiers. An IRI in an old vocabulary
continues to identify its original term. The [pinned TransDisco comparison](checked-discovery.md#compare-a-pinned-operation-with-transdisco)
has an explicit, fixture-only translation for its historical baseline.

## Renamed functions

These functions have new names. The old names no longer resolve, so update
programs that call them. Arguments and results are unchanged.

| Old | New | Namespace |
| --- | --- | --- |
| `splitText`, `joinText`, `replaceText` | `split`, `join`, `replace` | `std::text` |
| `lowercase` | `lower` | `std::text` |
| `cat` | `format` | `std::text`, moved from `std::nn` |
| `lower` | `tabulate` | `std::tensor` |
| `mapPut`, `mapLookup`, `mapDelete`, `mapEntries` | `put`, `get`, `drop`, `entries` | `std::collections` |
| `stableIndices` | `sortOrder` | `std::collections` |
| `least` | `fixpoint` | `std::math` |
| `float32` | `toFloat32` | `std::nn` |
| `hex`, `base64` | `fromHex`, `fromBase64` | `std::binary` |
| `utf8` | `toUtf8` | `std::encoding` |
| `fold` | `iterate` | `std::prelude`, `std::nn` |
| `length` | `count` | `std::prelude`, `std::nn` |
| `checkpoint` | `recompute` | `std::diff`, `std::nn` |

The
literals `hex"ff"` and `base64"/w=="` keep their spelling.

`count` measures lists, sets, rows, axes and the first axis of a tensor.
`size` now accepts only a stored index. `min` is new and mirrors `max`.

## Names in expressions

In a module that uses `...std::`, `pub` or `{ name } = module`, a bare name in an
expression must now be bound. It no longer turns into an RDF term of the default
vocabulary, so a misspelled name is an error that suggests the right one.

| Before | Now |
| --- | --- |
| `subjects(view, [ada, bo])` | `subjects(view, [::ada, ::bo])` |
| `rule([[?p, joined, ?b]], …)` | `rule([[?p, ::joined, ?b]], …)` |
| `x: Float32[[a, b]]` | `x: Float32[[::a, ::b]]` |

Facts, graphs, patterns, shapes and class names in types keep their bare names. So
does a term that the same file describes with a fact. `ebo check` lists every place to
change. Files without those imports are unaffected.

A query that returns no rows now warns when a property it needs occurs nowhere in the
graph and a similar one does.

Results follow the same rule. `ebo run` prints a term as `x = ::bo`, a row as
`?who = ::ada` and a relationship as `edge(::parent)`, so a printed value can go back
into a program. Facts in an explanation still read `bo likes tea.` The `--json` output is
unchanged.

## Choices

`when { test: value; test: value; otherwise: value; }` is the guarded expression
for an ordered chain of conditions. Its single final `otherwise` arm is required;
conditions and values remain lazy as in nested `if` calls. The earlier
`if { test => value; else => value }` remains valid. The call
`if(test, yes, no)` stays for a single condition. A reached non-Boolean condition
reports `a condition must be a Boolean`.

## One home for each library name

Every library name is declared in one namespace. A domain prelude such as
`std::nn::prelude` still opens the names of neighbouring namespaces, so programs
that open preludes need no change. Otherwise import from the home. The error for the
old path names it.

| Name | Import from |
| --- | --- |
| `exp`, `log`, `sqrt`, `rsqrt`, `sin`, `cos`, `tanh`, `erf`, `sum`, `mean`, `min`, `max` | `std::math` |
| `tensor`, `reshape`, `slice`, `gather`, `transpose`, `matmul`, `shapeOf`, `dtype`, `toList` | `std::tensor` |
| `gradient`, `jvp`, `vjp`, `valueAndGrad`, `stopGradient`, `recompute`, `batchMean` | `std::diff` |
| `relu`, `sigmoid`, `causalSoftmax` | `std::nn` |
| `map`, `count`, `concat`, `iterate`, `first`, `ordered`, `take`, `at` | `std::collections` |
| `edge`, `subjects` | `std::relations` |
| `cards` | `std::ui` |
| `observe` | `std::session` |
| `uniform` | `std::random` |
| `matchesRegex` | `std::text`. `std::regex` is gone |
| `Int`, `Bool`, `Float32` and the other types | `std::types` |

`std::prelude` is unchanged. `split` on a random stream is now `substream`, and `split`
is for text only. The alias `std::math::linear` is gone. Use `std::tensor`.

## Precision of number functions

`sqrt` of a plain number used to round to `Float32` while `exp` kept `Float64`. Every
number function now keeps the precision of its input, and exact numbers give
`Float64`. `sqrt(2)` is 1.4142135623730951. `sin`, `cos`, `rsqrt`, `silu` and `gelu`
now accept plain numbers too. Tensors behave as before.

## Changed commands

The everyday commands stay at the top level: `new`, `run`, `check`, `test`,
`fmt`, `repl`, `doc`, `apply`, `save`, `chat`, `add` and `lsp`. The rest moved into
groups. The old names no longer work, so update scripts that call them. An old
name prints its new one. Arguments are unchanged unless the table says so.

| Old | New |
| --- | --- |
| `lint`, `typecheck` | `check`, which now reports both |
| the type listing of `typecheck` | `check --types` |
| `check`, for syntax only | `check --syntax` |
| `store init DIR FILE` | `db commit --journal DIR 0 FILE` |
| `store head`, `store show`, `store watch` | `db head`, `db show`, `db watch` |
| `store apply DIR BASE NAME --remove OLD --add NEW` | `db patch DIR BASE OLD NEW --name NAME`, with `-` for a missing file |
| `dataset …` | `db …` |
| `export`, `extract`, `roundtrip`, `exchange` | `data …` |
| `fetch`, `link`, `build`, `invoke`, `release`, `publish`, `std` | `package …` |
| `serve`, `state`, `transaction`, `subscribe`, `stream`, `actors`, `io`, `process`, `session`, `ui`, `cluster` | `app …` |
| `generate`, `tokenize`, `quantize`, `branch`, `document`, `investigate`, `tensor`, `neural` | `model …` |
| `discover`, `synthesize`, `skill` | `learn …` |
| `compile`, `verify`, `plan` | `proof compile`, `proof verify-code`, `proof plan` |
| `tree`, `symbols`, `coverage`, `debug`, `vm`, `profile`, `bench`, `limit`, `effects`, `infer`, `maintain` | `inspect …` |
| `compute`, `accelerate`, `native`, `compare` | `device …` |

Flags now follow the whole command: `app session start --locked` and
`app ui replay --html`, where `--locked` and `--html` used to come first.

`db` opens a journal directory or a database file and picks the reader from
the path. Neither format changed, so saved journals and databases need no
conversion.

Plain output from `run` now prints paths, rules and tensors in Ebo's notation.
Programs that read Ebo's output should pass `--json`, which is unchanged.
