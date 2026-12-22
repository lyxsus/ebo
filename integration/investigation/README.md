# M33 · Branching investigation

Run from Ebo with `ebo branch integration/investigation/branch.ebo integration/investigation/tree.json`.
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
