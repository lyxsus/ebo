# M33 · Branching investigation

Run from Ebo with `ebo model branch integration/investigation/branch.ebo integration/investigation/tree.json`.
Each request supplies new token IDs and optionally a zero-based earlier parent.
The host binds tokens, position and carry. Ebo returns a numeric list nextState
and an answer. In this example a rolling recurrence and uniform causal
attention give [11,2] and [14,3] for the two children. The final two rows
recompute both answers from scratch. Check the reusedTokens counters.

A tree runs on CPU with one linked program, one immutable weight pool and
one cache per live parent. A root starts empty. A child copies a KV layer
on first write and receives the parent's numeric state. The last child
takes ownership. Every path must preserve the same attention layer ordering.
No cache crosses invocations, weight changes or authority boundaries.
The host accepts up to 4096 steps and 4096 tokens per step. Memory depends
on the live frontier and prefix lengths. Schedule depth first when feasible.

## M34 · Larger activations

`ebo run --select answer integration/investigation/window.ebo` applies two
suffix queries to four keys. The first sees three values, the last four.
Keys and values share a shape, and queries end at the last key position.

Use `ebo --tensor-cells 4194304 run FILE` to opt into larger numerical
arrays. The same prefix works with branch. The default is 1048576 and
the maximum is 16777216 per numerical array. The aggregate AD tape,
matrix work, sequence and serialization budgets remain separate.

## M36 · Local evidence selection

From the Ebo checkout with a trusted local MLX-format Qwen3-4B 4-bit
group-64 snapshot in `MODEL` and the Apprentice zoning development PDF in `PDF`:

```sh
cargo build --release --locked -p ebo-cli
target/release/ebo model document "$PDF"
target/release/ebo model tokenize "$MODEL" "Which provision applies?" --chat
target/release/ebo model investigate integration/investigation/apprentice.ebo \
  "$MODEL" "$PDF" "What minimum porch area qualifies for the main entrance option?" --metal
```

No external inference or document service is involved. Omit `--metal` for CPU.
The checkpoint must have tied embeddings, tokenizer.json, a compatible string
chat template in tokenizer_config.json, config.json and SafeTensors weights.
Chat uses one user message and disables thinking. Inputs and templates are trusted.
The reader accepts up to 64 MiB of PDF with a text layer, UTF-8 text, Markdown,
JSON or HTML. Extraction order can differ from visual reading order.

The Rust host constructs 144-word windows at stride 72 within each page.
Each index row records presence of distinct lowercase alphanumeric query terms
of at least three UTF-8 bytes (1–64 terms, at most 8192 matching rows).
`acquire` in [apprentice.ebo](apprentice.ebo) scores the rows using reciprocal
frequency with smoothing 16. The host removes the selected page and repeats
until three windows on distinct pages have been opened or the index is exhausted.
The excerpt includes up to 72 earlier words. If it begins at the top of a page,
the optional `lead` field cites the preceding page’s last 32 words separately.
That context is visible to the model and counts toward its token limit.
The linked [decoder](../../examples/transformers/qwen3-affine.ebo) consumes
the prompt in 32-token chunks (1024 total maximum). `choice` scores single
token labels A through C as available and X for abstention. No matches skip
the model. This is a constrained passage decision with a fixed acquisition
budget. It does not train a controller or verify the text's interpretation.

`sha256` identifies the original file. For each opened passage slice
`pages[page - 1]` from `ebo model document` as UTF-8 bytes over `[start,end)`.
The slice must equal `text`. X produces null evidence. Check the passage's
scope and adjacent clauses before relying on it.

### Development check and known failure

Model snapshot `mlx-community/Qwen3-4B-4bit` at
`4dcb3d101c2a062e5c1d4bb173588c54ea6c4d25`, local 54-page `ch_2.pdf`
SHA-256 `0d84016a55dc4821d82a3230d672a83d44984033c37326b3baa6f301aab4753e`.
On the P2 question above, 64-word windows cut off the area clause.
Increasing to 144 alone still missed it. Including the preceding stride
and the previous page's closing lines exposed the clause in B on page 20.
The model still chose A on page 29 (garage exception, 48 square feet)
instead of B (main entrance option, 25 square feet). The run used 847
prompt tokens. Appending “How solid does the roof need to be?” used 856
and gave the same wrong result. Both selected the first lexical candidate.
These are development checks on a fixed document. No generalization or
neural improvement is established.
