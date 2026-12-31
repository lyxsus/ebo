# Incremental dependencies (development prototype)

The native successor is the explicit
[dependency scheduler](../../crates/ebo-runtime/src/incremental/dependency.rs),
documented in [implementation architecture](../../docs/architecture.md#explicit-dependency-revisions).
The original Ebo implementation and its qualification remain here as the
semantics baseline.

A pure, topologically ordered dependency graph with a supplied evaluator.
The snapshot stores the full graph definition, an evaluator-version token
and all observable values. An input revision may replace only input nodes.
A derived node is evaluated only when one of its dependency values changes.
Propagation stops when the output does not change. A value may carry a
complete provenance object; removing one of two witnesses changes the
proof but need not change the answer.

Run the independent qualification with an existing debug CLI:

```sh
sh research/incremental/check.sh
```

Six sequential revisions matched an independent Ebo full rebuild with 7 derived
evaluations instead of 30, including a diamond, a no-op revision, an
unchanged derived value, redundant witness withdrawal and final withdrawal.
Five negative controls refuse stale evaluator version, edits to derived
nodes, duplicate input edits, cycles and effectful nodes.

This is a semantics prototype, not a general runtime feature or a measured
wall-clock speedup. It walks the full topological list, stores whole
snapshots, requires trusted prior state and a stable pure evaluator version,
and does not maintain a reverse adjacency index. No automatic detection of
effects, parallel schedule, lazy subscriptions, memory bound, recursive
fixed points, or arbitrary operator synthesis is claimed. Future work:
persistent sparse dirty frontiers, revision/effect contracts, real consumer
adapters and full-program evaluation parity.
