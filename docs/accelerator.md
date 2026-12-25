# M15 · From RDF counts to checked GPU execution

[One policy across M11–M15](../examples/compiler/pipeline.ebo) · [Graph scorer](../examples/neural/device.ebo) · [Three updates](../examples/neural/fit.ebo) · [Independent comparison](../conformance/compare_device.py)

Bo wrote two papers. One matches both requested topics. The other
matches logic. The policy counts **distinct papers**. The model sees
**counts per topic**, so its row for Bo is `[1, 2]`. Removing the first
paper's logic match changes this row before it changes eligibility.

## Run the complete policy

From the Ebo checkout, build the CLI and use the same source for
ordinary evaluation, worker execution and a read-only browser replay.

```sh
cargo build --locked --release
bin=target/release/ebo
file=examples/compiler/pipeline.ebo
model=examples/ui/ranker.json
ns=https://example.org/review
dir=$(mktemp -d target/pipeline.XXXXXX)
$bin run --checked --select decisions "$file"
$bin run --checked --live-ranker "$model" --device auto "$file"
$bin app cluster run "$file" deployment short examples/compiler/workers.json "$dir/read" --verify
$bin app ui replay --html "$file" history --live-ranker "$model" --device auto \
  "$ns/q" "$ns/bo" > "$dir/view.html"
echo "$dir/view.html"
```

The [query plan](execution.md), [index](representation.md) and
[placement preview](distributed.md) each return one answer per snapshot.
`answer(preview(...))` requires a resolved scalar answer. It fails on
a residual or unknown result. A preview always uses an in-memory simulation.
Only the separate `app cluster` command starts workers.

| Snapshot | Three answers for Bo | Bo's ranker input | Ordered visible reviewers |
| --- | --- | --- | --- |
| `initial` | All accepted | [1, 2] | Eli 0, Bo −1 |
| `changed` | All accepted | [1, 1] | Bo 0, Eli 0 |
| `short` | All report `count ?w 1/2` | Withheld | Eli 0 |

The [live view](live.md) applies the eligibility rule to everyone before
scoring. The query-specific index observes Bo alone. Ranking grants no
authority to change the roster. The inspector shows the supporting papers,
exclusion reasons, model inputs, selection and focus. Select **Scoring
receipt** to see the requested and actual device, model, draw, comparison
and any fallback. Each `deviceBatch` is a zero-based index into the current
run's receipt list. A later restoration can have the same graph digest
and a different batch. The six frames use batches 0, 1, none, 2, none, 3.
A cache hit does not dispatch a kernel. A fresh CPU rebuild checks the
complete display independently.

## Train without writing the model

The [training fixture](../examples/neural/scorer.json) uses different
weights and a four-reviewer axis for numerical checks. It has no role
in the policy decision.

```sh
model=examples/neural/scorer.json
route=https://example.org/review/backward7
$bin check --json examples/neural/device.ebo
$bin run --checked --device cpu --model "$model" --select scores examples/neural/device.ebo
$bin run --checked --device auto --model "$model" --allow-backward "$route" examples/neural/device.ebo
$bin run --checked --device auto --model "$model" --allow-backward "$route" examples/neural/fit.ebo
```

A forward call needs a model. A derivative or update also needs the
host grant matching the model's return route. The source and the frame
cannot supply that grant. The CLI type checker lists potential direct
calls in `hostCalls`. An editor hover explains the requirement without
running the model. This check covers resolved direct calls in inspected
declarations. A branch may stay unevaluated and higher-order calls may
only be known at runtime. Runtime authorization always applies.

```ebo
:: = <https://example.org/review/>.
ctx = snapshot(load("../review.ttl"), infer: subclass).
features = pattern(?r, ?t) { ?w { author ?r; topic ?t }. }.
prediction = scoreGraph(ctx, features, s7).
upstream = keyed(keys(prediction), [1, 2, 3, 4]).
back = graphPullback(ctx, features, s7, upstream).
targets = keyed(keys(prediction), [2, 1, 1, 1]).
step = trainGraph(ctx, features, s7, targets, 1 / 32).
next = continueTraining(step, keyed(keys(updatedScores(step)), [2, 1, 1, 1]), 1 / 32).
```

`s7` names the snapshot in the feature contract. It must match the
declared IRI. Graph score receipts also bind a local revision derived
from the actual graph, profile and completeness declarations, plus the
ordered predicates and directions of the two-edge pattern. Two graphs
that give the same matrix can therefore have different receipts. These
checks give local consistency. The host remains responsible for assigning
the graph to the intended public name.

* `scoreGraph` derives counts on the ordered model axes. It keeps the
  private paper identity until both edges match. The standalone frame
  equivalents are `scoreFrame(f)`, `framePullback(f, upstream)` and
  `trainFrame(f, targets, rate)`.
* `graphPullback` returns derivatives with respect to the numerical
  features and parameters. Use `featureGradients(back)` and
  `parameterGradients(back)`. The bias is the final parameter. The
  fixture scores are [5, 3, 3, 3]. Its upstream vector gives parameter
  gradients [10, 11, 10]. An integer count is treated as a numerical
  input at this boundary. No operation differentiates an RDF assertion.
* `trainGraph` computes half the sum of squared errors over unmasked
  rows. The upstream derivative is prediction minus target, giving
  [9, 12, 9] as the first parameter gradient. An SGD step subtracts
  `rate * gradient` from each parameter. The first updated weights are
  [0.71875, 1.625] with bias −0.28125. The rate must be finite and
  positive in the model precision. A loss decrease is never assumed.
* A training value contains the gradients, new parameters and score
  revision. Inspect `lossBefore`, `lossAfter` and `updatedScores`.
  `continueTraining` retains the frozen batch and graph factors. It checks
  the next prediction receipt and current grant. Reusing the first target
  vector as-is fails because its keys belong to the earlier prediction.
  The three losses after updates in the fixture are 3.1171875,
  0.9313030242919922 and 0.2839613165706396. Model files remain unchanged.

## Device selection and receipts

| Option | Behavior when a scorer is evaluated |
| --- | --- |
| Omitted | Auto: try Metal and report any CPU fallback |
| `--device cpu` | Full reference path with receipts |
| `--device auto` | Try Metal, use the checked CPU result if unavailable, unsupported or outside the numerical contract, and record the reason |
| `--device metal` | Require actual Metal execution. Report a device error on failure |

Native modular `ebo run` also defaults to Auto for ordinary tensor computations. It probes Metal before evaluation, reports the requested and selected backend and fallback in JSON, and stops rather than replaying partially executed work after a dispatch error. Use `--device cpu` to pin benchmark runs; `--reference` always uses CPU. The product counters cover the tracked derivative/adapter paths, not every operation.

With `run --json`, the top-level `device` list records each evaluated
batch, including the forward checks before a pullback. An empty list
means no batch executed. `app ui replay` accepts the option after
`--live-ranker MODEL`. It leaves the independent reference rebuild on
CPU. Invalid models, missing grants, stale keys and nonfinite reference
operations fail before a result can be issued. A fallback cannot grant
an operation. The [M8 wire commands](neural.md) keep their CPU protocol.

The macOS implementation uses [objc2-metal](https://docs.rs/objc2-metal/0.3.2/objc2_metal/)
and [Metal compute command buffers](https://developer.apple.com/documentation/metal/performing-calculations-on-a-gpu).
Only the [bundled kernels](../crates/ebo-runtime/src/neural/device/kernels.metal)
can execute. Ebo code cannot provide shaders, buffer offsets or thread counts.

For graph inputs the CPU constructs two sparse factors and an exact M7
reference. On the device, a thread intersects the sorted paper lists
for one author and one topic. The next kernel reads the resulting counts
directly. Additional passes compute the pointwise affine or tanh response,
the reverse pass, the parameter reductions and optionally a rescore.
One command buffer retains the intermediate arrays until completion.
Frame inputs start at the forward pass. Each reduction uses a fixed
order with one writer per output. Masked rows and their gradients are
zero. Shared and per-row multipliers remain fixed for the named draw.

Metal accepts Float32 models with Int32 or Float32 inputs. Counts require
Int32. M8 bounds a frame to 1,048,576 elements and each axis to 65,536
keys, with room for the bias on the parameter axis. Additional kernel
limits cap each sparse factor at 1,048,576 entries and total worst-case
intersection work at 67,108,864 index visits. Float64 remains available
on CPU. All model inputs, gradients, updates and comparison values must
be finite.

Every accelerated call also runs a full CPU oracle. Counts must agree
exactly. Scores, gradients, updated parameters and rescored outputs
must satisfy `abs(candidate - reference) <= 1e-5 + 1e-5 * abs(reference)`
element by element. Ranking and proposal identifiers require identical
score bits including signed zero. Receipts cover the selected outcome and
include `maxAbsError` against the CPU. The independent suite checks losses
against an analytic oracle. This implementation tests numerical agreement
and device integration. It makes no speedup claim and does not provide
arbitrary model execution, multi-device training or a CUDA/TPU backend.

## Verify

```sh
cargo test --workspace --locked
uv run --locked --group conformance python -m conformance.compare_device target/release/ebo
```

On a Mac with a visible Metal device, run both strict checks.

```sh
cargo test --release --locked -p ebo-runtime --test device -- --include-ignored
uv run --locked --group conformance python -m conformance.compare_device target/release/ebo --device metal
```

The ordinary suite leaves two hardware-only tests opt-in. The Python
comparison checks five sparse graphs and 32 dense cases spanning type,
mask, activation, draw and shape. It also checks three chained updates,
worker decisions at three snapshots and the six-frame view. A strict
hardware comparison checks all 198 receipts for actual Metal execution.
