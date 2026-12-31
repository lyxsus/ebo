# Exact finite probability factors

This native Ebo module works with finite unnormalized integer masses. Dividing
numerators by their common total is unnecessary for comparing posterior expected
loss, and carrying the denominator preserves exact normalization.

- `alignProduct(left, right)` multiplies two sparse factors after aligning
  shared axis names and matching their coordinate keys. It preserves left axis
  order and appends right-only axes. A missing coordinate has weight zero.
- `marginalize(factor, keep, mode)` reduces eliminated axes by sum or max and
  emits axes in the requested order. Sum-product gives marginal mass.
  Max-product gives the highest surviving weight per coordinate. Scalar
  aggregation over empty support has mass zero.
- `normalize(factor)` returns the factor's numerator cells and total as a
  common denominator, with `valid: false` for zero total.
- `decide(rows)` conditions one prior on one likelihood per row. Input
  rows have `prior` (positive integers), `likelihood` (nonnegative integers),
  and `loss` (an array of action rows of signed integer losses). All state
  vectors share one caller-defined ordering. Output fields are `mass`
  (elementwise prior times likelihood), `total` (sum of those masses), `risks`
  (dot products of each loss row with mass), `choice` (lowest index at minimum
  risk), and `valid`. Zero evidence preserves the correctly shaped zero masses
  and risks and returns choice −1. Empty dimensions, inconsistent dimensions,
  or out-of-domain integers yield empty arrays, total zero and choice −1.

A sparse factor has form
`{"axes":["state"],"cells":[{"key":["left"],"weight":3}]}`. Axes and stored
coordinates must be distinct. Shapes, nonnegative weights and requested axes
are checked. Factor errors surface as Ebo guarded-expression refusals. The
JSON interface expects integer literals and requires serialized integer
results to fit its 64-bit representation. This reference join loops over
stored pairs and targets small finite factors.

When multiplying observational factors, the caller must encode the appropriate
conditional dependencies in the graph and maintain evidence identities to
prevent accidental double counting. The numerical interface consumes masses
with a shared scale for each vector and performs exact sum- and max-product.

From the Ebo repository root, with the existing release binary:

```sh
target/release/ebo apply research/omega8/probability.ebo decide \
  '[[{"prior":[2,1],"likelihood":[1,4],"loss":[[0,3],[2,0]]}]]'
sh research/omega8/check.sh
```

The check keeps the 50 original [decision vectors](decisions.json) and
compares the entire ordered result against the digest of the independent
integer oracle. It also checks five malformed rows and eleven factor cases.
