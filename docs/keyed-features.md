# From RDF subjects to keyed tensors

A projected subject supplies a **row key**. A selected field or a public
feature function supplies a **column key**. A tensor annotation chooses
the storage type, checks coverage and puts both axes in the requested
order. Two subjects with equal values still have separate rows.

## Project fields and relationships

```ebo
...std::rdf::prelude.
...std::tensor::prelude.
:: = <https://example.org/>.

bo { salary 5000; age 32 }.
cy { salary 5000; age 32 }.
paper author bo.
people = subjects(self, [::cy, ::bo]).
papers = subjects(self, [::paper]).
fields = [::age, ::salary].
X: Float32[people, fields] = people::{salary, age}.
Y: Float32[_, _] = people::{age, salary}.
A: Bool[papers, people] = edge(::author).
pay = X[::bo, ::salary].
evidence = cellEvidence(X, ::bo, ::salary).
```

The rows of `X` and `Y` are Bo, Cy. The field order of `X` comes from
`fields` even though the projection asks for salary first. `_` retains
the inferred keys. `pay` is 5000. The incidence matrix has one row,
`[true, false]`. See the [typed query version](../examples/features/strict.ebo).

- Bind a graph with `subjects(source, unaryPattern)` or
  `subjects(source, [keys])`. The latter fixes the driving domain even
  when a particular property is incomplete. A plain list of IRIs has
  no graph in which to read a property.
- Subject axes require complete driving keys. Graph-bound axes retain
  the snapshot. A permutation of those keys can request a layout.
  It cannot change the revision. Choose explicit stable identifiers
  for rows that must survive a reload. Blank nodes are unsuitable
  as persistent keys.
- The projection and the contract must cover exactly the same keys.
  Duplicate, extra and missing keys are errors. Adding an earlier key
  changes an ordinal without changing the meaning of `X[::bo, ::salary]`.
  See [ordering and keyed arithmetic](order.md).
- A numeric cell needs one established scalar. Repeated paths to one
  RDF term count as one endpoint. Two distinct values fail. A nested
  record needs a further projection or reduction. A relationship used
  as an incidence matrix takes two explicit subject axes from the same
  view. An endpoint outside the target axis is an error. A false cell
  needs evidence of exclusion.
- String literals never become numbers by guessing. RDF numeric types
  are checked against their lexical space. Integers must fit the requested
  integer range. Conversion to a float uses binary64 as an intermediate,
  with `xsd:float` first read at binary32 precision. Values round to the
  target floating format. This can lose precision or underflow. Nonfinite
  input and overflow are rejected. Boolean cells use Boolean values.

## Retain the difference between zero, absence and uncertainty

```ebo
...std::rdf::prelude.
...std::tensor::prelude.
:: = <https://example.org/>.

bo { age 30; salary 0 }.
cy age 40.
people = subjects(self, [::bo, ::cy]).
raw: Float32?[people, [::age, ::salary]] = people::{age, salary}.
observed = present(raw).
prepared = fill(raw, (salary: 0)).
retained = completeRows(raw).
whyCy = cellEvidence(prepared, ::cy, ::salary).
```

The question mark applies to **each cell** of this two-dimensional table.
`present` is true for Bo's zero and false for Cy's missing salary.
`fill` supplies zero for Cy. `present(prepared)` still distinguishes the
two origins. `completeRows(raw)` retains just Bo and his key.

| Cell state | What a consumer can do |
| --- | --- |
| Established scalar | Read it by key, inspect its paths and use it in a dense operation. |
| Proven absent | Observe a false mask bit. Supply `fill(table, scalar)` or a record of defaults keyed by column. |
| Unknown or unavailable | Retain an obligation. `resolveCells` can request a typed observation. |
| Denied | Report a blocked observation. A fill or a serialized claim cannot override access policy. |
| Malformed, conflicting or multivalued | Report invalid evidence. Resolve the inconsistency at its source. |

A strict annotation requires every cell. An optional one keeps individual
obligations visible. `present` and `fill` leave unresolved entries pending.
`completeRows` explicitly drops every row with an unsettled or absent cell.
This changes the population. Use it only when that is the intended query.
The original table remains inspectable. `cellEvidence` reports the row,
field, snapshot, status and paths, with a reason or origin when applicable.

[The payroll example](../examples/features/resume.ebo) knows Bo's age.
Reading that one cell does not require his salary. For the whole table,
`resolveCells(raw, "payroll")` requests one scalar at the declared precision
for each pending cell. It checks for denial and invalid entries before
requesting anything. The [session journal](sessions.md) checks the
source, channel, request ID and live grant. A reply updates the derived
table. It adds no RDF assertion. The [Atlas replay](../integration/atlas/README.md#resolve-an-unknown-cell)
branches from one checkpoint into three answers.

## Compute a column

```ebo
...std::rdf::prelude.
...std::tensor::prelude.
...std::prelude.
:: = <https://example.org/>.

bo { employer east, west }.
east salary 5000.
west salary 5000.
people = subjects(self, [::bo]).
columns = {
    salaryAt(org) = unique(org::salary).
    pub total(p) = sum(map(salaryAt, p::employer)).
}.
features = columns::{total}.
X: Float64[people, features] = featurize(people, features).
income = X[::bo, ::total].
```

The answer is 10000. A path directly to `salary` has one distinct endpoint.
Mapping over employers retains both contributions. `featurize` applies
each callable in a closed projection to each driving subject. Its public
member names become column keys in the calling vocabulary. Choose the
axis explicitly when trained weights depend on a particular order.

- [Computed columns](../examples/features/computed.ebo) use
  [public functions](../examples/features/columns.ebo) in a sibling file.
- [Shared gradients](../examples/features/gradients.ebo) give categories
  `b, a, other` the gradients `1, 2, 0`. The parameter vector is trainable.
  The graph supplies observations. `categorical(value, keys, unknown: "error")`
  returns a zero-based ordinal. An explicit fallback key must belong to
  the vocabulary. Neither option supplies a missing observation.
- [An edit and a global reduction](../examples/features/edits.ebo) compare
  `refreshFeatures(previous, subjects, features)` with fresh evaluation.
  `featureChanges` lists recomputed cells. The direct single-field fast
  path checks the function identity, fresh endpoints and completeness
  before reusing a scalar with fresh evidence. General functions are
  evaluated again. Recompute dependent reductions. One changed age can
  change both softmax outputs.

## Compare execution paths

```sh
cargo build --locked -p ebo-cli --bin ebo
target/debug/ebo run --checked --json examples/features/strict.ebo
target/debug/ebo run --checked --json examples/features/gradients.ebo
target/debug/ebo run --checked --json --select distribution examples/features/edits.ebo
target/debug/ebo run --reference --checked --json --select distribution examples/features/edits.ebo
cargo test --locked -p ebo-cli --test features
cargo test --locked -p ebo-runtime --test relations
```

The reference path disables the direct column specialization and numeric
score reuse. The [Atlas comparison](../conformance/oracle/workloads/atlas.ebo) adds
an independent scalar evaluator. These checks cover bounded in-memory
tables and specific numerical contracts. They do not establish equivalence
for arbitrary optimizing rewrites.
