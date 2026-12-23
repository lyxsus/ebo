# Deterministic relations and keyed tensors

Run `ebo run --checked examples/training/keys.ebo`. The [example](../examples/training/keys.ebo) stores Bo's row in slot zero and inserts Ada before him in logical order.

## Order and evidence

`ebo-order/1` compares IRIs by their exact strings, followed by other ground terms by their lexical N-Triples spelling. Tuples compare lexicographically in public column order. This gives a total order on stable keys. Two lexical representations of an integer can be different RDF terms. Ties on the entire key represent one membership with potentially many witnesses.

```ebo
:: = <urn:demo:>.
g = graph { cy active yes. bo active yes. }.
p = pattern(?person) { ?person active yes. }.
s = snapshot(g, complete: [active]).
people = match(s,p).
known = first(people).
proven = minimum(s,p).
```

- `count` and `contains` can observe membership without sorting. Rows already store ordered keys. A graph uses a bounded heap for `first`, `take(g,n)` or a positional prefix. `ordered` and `enumerate` materialize the sequence. `rows[i]` is zero-based. `position(rows,bo)` is a logical rank. Unary rows yield terms and multi-column rows yield lists. Explicit lists and axes retain their own order.
- Graph equality checks the named graph catalogue and each triple set. Blank identity stays scoped. Use `isomorphic` for comparison up to blank renaming. Ordered graph members are triples or named quads with graph name first. Source occurrences, original bytes and proof records stay available separately. Give anonymous nodes explicit stable keys before exporting a persistent order.
- `orderCapabilities(x)` reports finite, nonempty, enumerable, ordered and indexed properties of supported values. The finite prefix budget is 1,048,576 entries. An unresolved or infinite expression has no implicit finite enumeration.
- `first` reads the present snapshot. `minimum(s,p)` checks a basic unguarded pattern under simple or subclass inference and requires declared completeness of its predicates, including subclass dependencies. Empty inputs fail. `minimum(s,p,[b,a])` also verifies disjointness, schema and exact answer coverage against the authoritative snapshot. This costs a reference evaluation and assumes the host's completeness declarations hold. A new revision requires a new check.

## Keys as dimensions

```ebo
features = [age,salary].
X: Float32[people, features] = [[2,3],[4,5]].
W: Float32[[salary,age], [score]] = [[10],[1]].
Y = X @ W.
salaryOfBo = X[bo,salary].
```

An extent can be a number, a unary relation, a set, a list of distinct RDF terms or an explicit `axis(space,keys)`. Lists are ordered. Relations are enumerated canonically. Keys match by exact identity, space and snapshot scope. Repeated keys, incomplete alignment and implicit mixing of a keyed axis with a positional axis fail. In the example, Bo scores `2 + 3 * 10 = 32`. A keyed numeric axis uses the number as a key. Use `positional(X)` before positional indexing.

`withAxes(data,[people,features])` names existing coordinates. `axesOf(X)` gives the logical axes. `reorder(X,1,[salary,age])` changes a view. `appendRows(X,[ada],Float32[[8,9]])` appends storage slots and orders the first axis by key. `storageSlot(X,0,bo)` reports the underlying index. An append can allocate a new immutable buffer while preserving existing slot numbers. Explicit lists on the remaining dimensions retain their order. `tensorBytes` and `toList` read logical order.

The keyed Float32 and Float64 CPU kernels support rank-two contractions via `@` or `matmul`, corresponding elementwise operations and scalar arithmetic. The shared dimension is sorted by key before accumulation. `reduceSum(t,"left")` rounds every addition in the tensor precision. `"pairwise"` uses a binary tree split at each midpoint. `"wide"` accumulates left to right in Float64 and casts once. Keyed reductions first put all keyed axes in canonical order. On `Float32[16777216,1,-16777216]` these policies give 0, 1 and 1. Parallel kernels need a separate equivalence check.

## Reproducible randomness

```ebo
rng = random(42).
init = normal(rng::init,[people,features]).
order = shuffle(substream(rng,["epoch",0]),people).
mask = bernoulli(substream(rng,["layer",3]),0.9,shapeOf(X)).
```

`ebo-stream/1` hashes the unsigned seed and domain-separated, length-delimited RDF terms or tuples. `rng::init` is shorthand for `substream(rng,"init")`. Using the same stream twice repeats the draw. Include a step or semantic key for fresh draws. No global mutable counter is advanced by evaluation or replay.

`uniform(stream,shape)` uses the high 24 bits of SplitMix64 for Float32 in [0,1). `normal` uses Box–Muller with libm. `bernoulli` produces a Float32 mask and `shuffle` uses Fisher–Yates with rejection sampling. With keyed shapes each draw is addressed by its own axis keys and positional indices. Inserting or permuting other rows leaves that draw unchanged. Passing only `shapeOf` drops keys, while `axesOf` preserves them. The one-argument `uniform(list)` still constructs a distribution.

The [test suite](../crates/ebo-cli/tests/ordered.rs) fixes the seed-42 uniform bytes and a shuffle, exercises reordering, serialization, source duplicates, incomplete knowledge and symmetric blank nodes, and checks all 36 combinations of three-key contraction order.
