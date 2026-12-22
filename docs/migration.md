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

`split` accepts text with a separator, or a random stream with a key. The
literals `hex"ff"` and `base64"/w=="` keep their spelling.

`count` measures lists, sets, rows, axes and the first axis of a tensor.
`size` now accepts only a stored index. `min` is new and mirrors `max`.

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
| `dataset …`, `sparql …` | `db …`, `db sparql …` |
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
