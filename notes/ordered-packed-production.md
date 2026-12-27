# Ordered packed production consumer

## Result

`PackedCursor` is now a production forward reader with checked seek, saturating
advance, and checked caller-sized batch reads. `Packed::for_each_key_bounded`
scans in windows, carries the prior key between windows, and can stop before
reading or between windows. It scans `starts` layouts by their compact code
directory. `Packed::keys`, which is used by `columnValues`, uses this consumer
for cell and starts layouts. The existing segmented key reader preserves its
bounded source windows and cross-segment keys. Plain Int64 cells decode directly
as signed values, including `-1`, and use signed lower-bound searches.

## Validation

Validation used `cargo test -p ebo-runtime --test ordered_packed`.

Result was 10 passed and 0 failed. Fixtures cover empty and singleton input, repeated
values (including a 4,097-row group with batch size 1), all-distinct and sparse
sorted values, negative and extreme `i64` values, and an independently
deduplicated vector oracle. Batch sizes exercised: 1, 64, 256, 1,024, and
16,384. Cursor checks cover seek, advance, exhaustion, and exact batch output.
Cancellation checks cover pre-scan cancellation and cancellation after three
windows inside a long duplicate group. A 1,000,000,000,000-row duplicate run
represented by two start offsets emits one key through the starts fast path.
LZ4 sorted cells with a duplicate group crossing compressed frames and 64-row
windows return `[0, 1, 2]` through the public `columnValues` call. A corrupted
LZ4 packed block returns an error through that public call and the consumer.
The exact ten-value full-width fixture keeps the `u64::MAX` offset in `ALL`
mode through point reads, signed lower/upper bounds, cursor seek and batches,
keys, and public `columnValues`. A compressed full-width `ALL` column also
returns its final `i64::MAX` row and the same ten distinct values. A malformed
non-`ALL` dictionary code remains rejected by checked point access.

Stages completed

1. Production cursor with checked seek, advance, and batch reads.
2. Signed plain-cell decoding and lower bounds.
3. Full-width `ALL` offset decoding and lookup.
4. Compact starts-directory key traversal.
5. Bounded distinct-key consumer with cross-window group state and cancellation.
6. `Packed::keys` collection path used by `columnValues`.
7. Targeted integration validation.

The seven general oracle fixtures emit `0, 1, 3, 1,
8193, 432, 401` keys, identical at each tested batch size and through
`Packed::keys`. The full-width fixture emits ten keys, including both integer
extrema.

## Bounded memory and limits

For a requested window of `B` rows, the cursor has its caller buffer (`8B`
bytes) and `span` materializes at most `B` decoded rows (`8B` bytes of logical
payload), plus vector capacity and fixed metadata. Segmented span assembly and
compressed cross-frame decoder scratch and page cache add storage. Those costs
and process RSS were not measured. `Packed::keys` retains its final list of
distinct values (`8U` bytes for `U` keys). The input decode stays windowed.

The consumer retains adjacent-equality semantics and assumes sorted input, as
`Packed::keys` did before this change. The caller can cancel
`for_each_key_bounded` through `keep_going`, checked before work and between
windows or start codes. `Packed::keys` supplies an always-true callback and
runs to completion.
Trademark, archive-load, benchmark, release-build, commit, and push work are
outside this package.
