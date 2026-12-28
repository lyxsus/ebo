# Typed column parity

Bind `columns = std::columns.` and retain `combine` as the compatibility
reference. The typed functions ge, lt and add reuse the same numeric kernels.
The operator integration test compares each cell against both the reference
and a fixed expected vector.

## Selection

`select(values, mask)` takes an Int64 or Float64 vector and an equally long
Int64 vector of zeros and ones. It retains rows marked one in original order,
including duplicates, and preserves the dtype and bits. Empty inputs and
all-zero masks yield empty vectors. A raw SPARQL error (-1) is invalid.
Ebonest resolves filter truth with `combine("==", truth, 1)` in
`engine/expression.ebo` before selecting.

`restore(selection, positions)` uses the existing checked gather operation.
Each Int64 position names a zero-based compact row. Output order and length
come from the route, including repeated indices. To recover an original
length N, the caller supplies N positions. No original length is inferred
or retained. An empty route succeeds even for an empty selection. Missing,
negative and out-of-range indices fail. The caller handles gaps explicitly.
Compaction alone cannot recover discarded values.

The synthetic layers fixture models duplicate solutions, resolved tombstone
flags, an empty run and three-valued filter truth. It compares selection to
gather over whereTrue. It does not execute the Ebonest layer merge.

## Root integration

Declare `mod operators;` and `mod selection;` in columns.rs. Register five
binary identities with signature `(2, &[])` in the columns module and native
inventory. Map columns::ge, columns::lt and columns::add to the corresponding
operators functions, and columns::select and columns::restore to selection.
Use the qualified native identity precedent of live::map to preserve RDF add.
Check static dispatch and standard module documentation before running

```sh
cargo test --locked -p ebo-runtime --lib program::columns::
cargo test --locked -p ebo-runtime --test column_operators --test column_selection
```

D03 remains conditional on typed parity. An isolated future comparison of
infix and typed expressions would need to preserve vector shape, scalar
broadcasting, checked overflow, unordered comparisons and scalar-only
behavior. No parser or scalar dispatch change is part of this fixture.
