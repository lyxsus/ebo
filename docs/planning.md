# Keyed relations and execution plans

Build with `cargo build --locked`. The examples below run from the repository root.

```sh
target/debug/rdfx run --checked examples/math/contraction.rdfx
target/debug/rdfx run --checked --json examples/compiler/plans.rdfx
target/debug/rdfx run --checked examples/neural/axes.rdfx
target/debug/rdfx run --checked examples/compiler/placement.rdfx
target/debug/rdfx run --checked examples/math/adjoint.rdfx
target/debug/rdfx run --checked examples/names/overview.rdfx
```

## Which question did we ask?

[Contraction](../examples/math/contraction.rdfx) uses the same Reviewer × Work
matrix `A` and Work × Topic matrix `T` in four ways. Each input is Boolean
incidence from a particular RDF snapshot. A triple with two source occurrences
occupies one cell.

| Request | Observation | Bo | Cy |
| --- | --- | --- | --- |
| `contract(A, T, Boolean)` | At least one work per topic | true, true | true, true |
| `contract(A, T, Natural)` | Number of works per topic | 1, 2 | 1, 1 |
| `asNat(A) @ asNat(anyOver(topics, T))` | Distinct works on either topic | 2 | 1 |
| `contract(A, T, Provenance)` | Paths with the hidden work and both proof roots | 3 paths | 2 paths |

The four distinct counts are **2, 1, 2, 2**. Summing paths gives 3, 2, 2, 2.
A two-work policy must exclude Cy. Projecting the topic axis with `anyOver`
first keeps one contribution for each qualifying work. Each `via` in the
provenance result identifies a work. Follow `left` and `right` to the
assertions, source occurrences and inference used on the selected view.

The compiler can discover the private axis from the pattern.

```text
onTopic = pattern(?r, ?t) { ?w { author ?r; topic ?t }. }.
observed = match(ctx, onTopic).
explained = lower(ctx, onTopic, reviewers, topics, Provenance).
```

The public columns set the row and column order. `lower` takes an explicit
slice of those two domains. It reuses the incremental query compiler's slot
allocation and accepts two positive, unannotated edges with one common private
slot. It discovers possible middle terms from the first edge and orients both
incidence matrices from the slots. Reversals, atom order and repeated RDF
assertions are covered by the [independent comparison](../conformance/compare_planning.py).
A mismatched private slot, an extra guard, unsupported structure or a
signature obligation gives a diagnostic. Use the general `match` evaluator
for other patterns. There is no implicit graph-wide conversion.

## Axes and missing entries

`axis(space, keys, snapshot: s)` requires unique RDF terms. A label, ordered
keys and snapshot identify the coordinates. An axis created from a graph
snapshot also carries its in-process identity. Independent graph loads cannot
accidentally agree through a matching text label. Use `keys(A)` and
`columnKeys(A)` to keep the full metadata. Unscoped lists default to space
`"rdf"` and snapshot `"local"`. A host assigning explicit labels is
responsible for those labels.

```text
a = keyed(["graphs", "logic"], [1, 2]).
b = keyed(["logic", "graphs"], [2, 1]).
positional = dot(values(a), values(b)).
byKey = dot(a, align(b, keys(a))).
```

Removing the keys produces 4. The aligned product is 5. A direct `dot(a, b)`
is an error. `align` permutes a vector or matrix rows only after checking
the complete key sets, space and snapshot. Use `transpose` before and after
to permute columns. `values` is an explicit positional projection.

`weighted(rows, cols, table, Natural)` takes a rectangular list of
nonnegative integer rows. `Boolean` expects Boolean cells. Internally, zero
or false is implicit at absent coordinates. A *missing key* is an error.
The Rust API also accepts sparse coordinates. It rejects duplicates, explicit
zero entries and out-of-range indices. `@` requires matching algebras.
`asNat` converts a Boolean relation to zeros and ones. `contract` with
explicit `Natural` accepts Boolean or Natural inputs. Natural operations use
checked u64 arithmetic. An overflow stops the request. `Provenance` requires
two grounded incidences. Its numerical projection counts paths and its
witness list retains their identities.

## Which plans were legal?

[Plans](../examples/compiler/plans.rdfx) runs `comparePlans(A, T, Natural,
repeats: 3)`. Each admitted execution must reproduce the reference cells
and, when requested, every path key and proof root. Its result contains one
record per candidate with law, refusal, selection, estimated work, input
layout bytes, transferred bytes and measured nanoseconds. Use `--json` for
all the fields. `contract` plans without timing. `optimize: false` withholds
reordering permission and selects the reference if feasible.

| CPU kernel | Computation | Admits evidence |
| --- | --- | --- |
| Reference | Enumerate pairs of nonzero cells | Yes |
| Indexed | Range lookup by shared coordinate | Yes |
| Sparse | Build compressed rows on the right and visit matches | Yes |
| Bitset | Intersect packed supports, optionally count set bits | No, requires unit inputs |
| Dense | Visit the row-major arithmetic product | No |

Selection minimizes estimated work, then logical input bytes, in stable
kernel order. The [cost functions](../crates/rdfx-runtime/src/tensor/plan.rs)
use dimensions, nonzero counts and the exact number of matching pairs.
Work units are heuristic. Logical sparse layout uses two 32-bit coordinates
and a 64-bit weight per entry plus row offsets for CSR. The estimate excludes
allocator, tree, key, proof and output overhead. This CPU backend incurs zero
device transfers. Each timing includes conversion, execution and output
construction, excluding the planner and verification. The small examples
support correctness checks only. They do not predict accelerator performance.

[Placement](../examples/compiler/placement.rdfx) makes a different choice.
`applyMany(A,T,[x,y])` compares dense `A @ (T @ x)` per vector against
reusing `A @ T`. One vector costs 42 versus 64 scalar multiplies. Two cost
84 versus 72. Both schedules execute on checked natural inputs. Caching
requires a bound on every intermediate in *both* schedules and space for the
product. If the bound is unavailable, the original order remains available
subject to its own checks. The symbolic `plan(goal, host)` in the example
illustrates future synthesis. The executed policy is the two-order model.

The implementation bounds each axis, nonzero table, dense projection and
path collection at 1,048,576 entries. It caps estimated per-kernel work at
2²⁶ and input layout at 128 MiB. Comparison requires a feasible reference
and 1–32 repetitions. A large sparse product can still execute when a full
reference comparison is infeasible. A batch accepts 1–4,096 vectors.
`A001` diagnoses incompatible inputs and `A002` reports numerical or
resource limits.

## Exact maps and approximate requests

[Adjoint](../examples/math/adjoint.rdfx) uses exact Gaussian rationals.
In code with no default vocabulary an unbound `i` denotes the imaginary
unit. An ordinary binding takes precedence. `inner(x,y)` conjugates the
first argument. `adjoint(A)` conjugates and transposes. `pullback(A,y)`
transports a cotangent under the standard Hermitian inner product for a
fixed linear map. The example gives 2 on both sides of the adjoint identity
and 12 with a plain transpose. `inverse(A)` requires a square invertible map,
replays elimination and checks both identity products.

`solve((A @ ?x) == y)` embeds a complex system into the rational block
matrix `[Re -Im; Im Re]`. The certificate and parametric families order
all real coordinates before all imaginary coordinates. Explicit solutions
are repacked and replayed against the original equation. Complex systems
admit at most 128 rows and 64 columns before embedding. Exact inverse
admits 128 rational or 64 complex coordinates, subject to the [solver
budgets](solving.md). A positional `vec` retains its M5 positional meaning.

`linearAlgebra(Float32)` and `linearAlgebra(Float64)` yield closed namespaces
with `norm` for exact real vectors and scalar `add`. The
[overview](../examples/names/overview.rdfx) passes this namespace through an
ordinary parameter. `Float32(x)` and `Float64(x)` explicitly round a scalar.
Nonfinite results are errors. The proposed `std` namespace is still unbound.

`checkDot(a,b,Float32,absolute: 0,relative: 0)` compares a floating candidate
to the exact keyed dot product. Inputs convert through binary64. Products and
left-to-right additions round separately in the selected dtype. The check
converts the final bits back to a rational and uses
`|candidate − reference| ≤ absolute + relative × |reference|`.
Both nonnegative tolerances default to zero. Only a passing candidate appears
in `accepted`. The certificate concerns that input alone. It supplies no
reassociation law. The [cancellation example](../examples/compiler/plans.rdfx)
makes the one-unit loss in Float32 visible.
