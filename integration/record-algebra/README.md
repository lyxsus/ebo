# Record algebra

The integration owner registers `mod records;` in program/mod.rs and adds
only `fromEntries` (arity 1) and `revise` (arity 2) to program/portable.rs,
program/collections.rs, ebo-modules/src/standard.rs and the collections.ebo
library documentation. Leave prelude exports and graph-program permissions unchanged.

## C02

Use the existing `entries(record)` operation. It emits rows in ascending
lexical field-name order. Each row must have exactly a string key and a value.
Input order is unrestricted. Repeated keys fail. Empty input yields an empty
record. Values retain their runtime representation, including null and IRIs.

In the collections dispatcher use the following arm with its existing aliases.

```rust
("fromEntries", [List(rows)]) => super::records::from_entries(rows.as_slice()).map(Record),
```

Run `cargo test -p ebo-runtime --test record_entries` and
`cargo test -p ebo-runtime --lib program::records::tests::wide_reverse_order_keeps_every_binding`
before qualifying revisions.

## C01

```rust
("revise", [Record(current), Record(patch)]) =>
    super::records::revise(current, patch.clone()).map(Record),
```

Revision refuses unknown keys and preserves unspecified fields. Both input
and output are checked for an IRI law plus a value, even with extra fields,
because checkRefinement accepts that shape. A string law remains ordinary data.
Reconstruction by fromEntries preserves all records, including receipt-shaped
data. Only checkRefinement with the expected law and predicate validates it.
To revise a refined subject, check the receipt, revise the subject and call
refine again. Fields has no attached contract metadata. Preserve evaluator
checks at declared boundaries and verify any source-specific contracts before
publishing a revision.

Run `cargo test -p ebo-runtime --lib program::records::tests` and
`cargo test -p ebo-runtime --test record_revision`. The latter runs both
state fixtures, including the interaction snapshot's C02 round trip.
