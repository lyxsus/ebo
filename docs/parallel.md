# Automatic parallel evaluation

`ebo-parallel` is a local, checked prototype for one selected value. Write
ordinary Ebo definitions. The planner finds dependencies and schedules
independent work. The standard `ebo run` evaluator remains the reference.

From the Ebo repository with dependencies cached, run

```sh
cargo build --locked --offline -p ebo-cli --bin ebo --bin ebo-parallel
target/debug/ebo-parallel integration/parallel/diamond.ebo result --plan
target/debug/ebo-parallel integration/parallel/orders.ebo result --workers 2
target/debug/ebo run --checked --json --select result integration/parallel/orders.ebo
```

## Reading the plan

In [the diamond](../integration/parallel/diamond.ebo), both branches need
`base`. The body of `right` reads it twice. A single completed definition
supplies both reads.

```ebo
...std::prelude.
base = 6 * 7.
left = base + 2.
right = base * base.
pub result = (left: left, right: right, total: left + right).
```

In this browser the reference evaluator computes the answer. Use the native commands above to see placement and timings.

The plan lists each demanded definition once with its source site, direct
reads and placement candidate. It can be inspected with `--plan` without
evaluating a body or probing a device. The planner follows linked lexical
bindings from the selected definition. Cycles, unknown dependencies and
unsupported demands stop planning. A plan alone says nothing about types,
actual device availability or successful execution.

The scheduler sends ready definitions to a pool of 1–8 workers (default 2).
Each links the same frozen source privately. A worker seeds a fresh evaluator
with just the results of that definition's reads. A missing dependency
cannot silently succeed by recomputing it. Unused definitions stay dormant.
The worker publishes an immutable result before dependents can start.
Readiness is checked on every completion, without a barrier between levels.
The final result uses source evaluation order within each expression.
A separate sequential evaluation starts with an empty cache, checks the
observable answer and supplies source-order evaluation errors. This extra
check is distinct from evaluating shared work once inside the DAG.

Trace entries are reported in plan order. Compare `start_ns` and `end_ns`
on the same monotonic clock for the execution order. Each interval covers
a worker's job, including input reconstruction, evaluation, any result check,
device dispatch and result transfer. Overlapping intervals on different
workers show concurrent jobs. They cannot establish simultaneous hardware
arithmetic or a speedup. The diamond regression uses a test-only rendezvous
with a timeout to prove both workers are in flight. Normal runs have no gate.

## Examples

| Source | Dependencies | Selected result |
| --- | --- | --- |
| [Fork](../integration/parallel/fork.ebo) | Two independent sums join | `23` |
| [Chain](../integration/parallel/chain.ebo) | Four dependent stages, forward references | `43` |
| [Diamond](../integration/parallel/diamond.ebo) | One shared product, two branches, one record | `{"left":44,"right":1764,"total":1808}` |
| [Depot](../integration/parallel/depot.ebo) | Independent CPU total and device-eligible depot counts | `{"items":[3,1],"total":4}` |
| [RDF orders](../integration/parallel/orders.ebo) | Shared snapshot, two incidence matrices, two contractions | `{"items":[3,1],"kinds":[2,1]}` |

Try the same RDF orders in the browser. The two products read the same snapshot and can run independently once both incidence matrices are ready.

```ebo checked none result
...std::prelude.
...std::rdf::prelude.
...std::tensor::prelude.
:: = <urn:warehouse:>.

requests = graph {
    ::o1 { ::depot ::a; ::needs ::kit, ::cable }.
    ::o2 { ::depot ::a; ::needs ::kit }.
    ::o3 { ::depot ::b; ::needs ::cable }.
}.
data = snapshot(requests).
orders = [::o1, ::o2, ::o3].
depots = transpose(incidence(data, ::depot, orders, [::a, ::b])).
products = incidence(data, ::needs, orders, [::kit, ::cable]).

counts = contract(depots, products, Natural).
kinds = contract(depots, products, Boolean).
pub result = (items: rowSums(counts), kinds: rowSums(asNat(kinds))).
```

In the RDF example, two orders at depot A request three items of two
distinct kinds. One order at depot B requests one item. Natural contraction
counts the items. Boolean contraction tests whether a kind occurs at least
once. The join uses the same order keys and the same snapshot instance.
Recreating a snapshot from the same graph for just one branch fails the
axis check. A worker copy of a single snapshot retains its private axis
identity while rebuilding the local index. Graph copies retain assertion
ranges and blank identities. Only cell values and axis identities cross
matrix boundaries. Proof queries and provenance contractions are excluded.

## Placement policy

```sh
target/debug/ebo-parallel integration/parallel/depot.ebo result --device cpu
target/debug/ebo-parallel integration/parallel/depot.ebo result --device auto
target/debug/ebo-parallel integration/parallel/orders.ebo result --device metal
```

- `cpu` keeps every task on the ordinary CPU evaluator.
- `auto` (default) considers whole-binding `contract` calls after their
  inputs arrive. Two binary matrices with identical shared axes and each
  dimension in 1–256 are eligible. The worker uses the existing Metal
  count kernel. Ineligibility or device failure runs the contraction on
  the CPU and gives a reason in `note`. Counts that fail the check are an error.
- `metal` requires at least one contraction and requires every contraction
  to succeed on Metal. Other definitions stay on CPU.

A Metal worker uses the counts from the GPU and does not repeat the product on
the CPU. It first verifies them with Freivalds' check, which multiplies both
sides by a random vector. A wrong count passes with probability below 2⁻⁶⁰. Only actual device
success gets `backend` set to `metal`. Hardware eligibility is a simple
rule here. It does not estimate whether GPU execution is cheaper.

## Supported fragment

One local UTF-8 source up to 64 KiB, up to 256 demanded unannotated value
definitions and a dependency depth of 64. The supported operations include
direct lexical reads, literals, groups, lists, records, strict arithmetic,
`sum`, `weighted`, `transpose`, `rowSums`, `values`, `asNat`, and whole-binding
`contract` with an explicit `Natural` or `Boolean` tag. The ordinary standard,
RDF and tensor preludes may be opened. The RDF subset permits explicit IRIs,
literal graphs without spreads, default `snapshot` on a literal or direct
graph binding, and `incidence`. No URL, package or file import is resolved.

Portable binding values are signed 64-bit integers, Booleans, strings, lists
and records, capped at 1 MiB of JSON per value. Exact fractions and larger
integers cannot be transferred as portable numbers. This is a diagnosed
limit. Matrices, literal graphs, snapshots, IRIs and lists of IRI keys may
serve as intermediate values. Select a portable observation such as
`rowSums` or `values`. Use trusted, small local examples. The budgets are
not a sandbox for arbitrary programs.

Functions, dynamic lookup, comprehensions, lazy conditionals, short-circuit
logic, host reads and effects are outside this planner. In particular, a
dead branch cannot be made eager by turning it into a task. An extension
to mutable operations would need evidence that the effects commute under
the promised observations, including errors, receipts and future reads.
Until then keep effect order explicit.

## Verification

```sh
cargo test --locked --offline -p ebo-runtime --lib program::parallel
cargo test --locked --offline -p ebo-cli --test parallel
# Requires a Mac with an accessible Metal device
cargo test --locked --offline -p ebo-cli --test parallel -- --include-ignored
```
