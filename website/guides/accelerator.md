# Take a training step

Suppose the four reviewers should score 2, 1, 1 and 1. The current predictions are 5, 3, 3 and 3. A training step asks how the error would change if each weight moved a little.

## Change the weights once

```ebo program score
batch = frame(load("./neural/frame.ebo")).
scores = scoreFrame(batch).
labels = keyed(keys(scores), [2, 1, 1, 1]).
step = trainFrame(batch, labels, 1 / 32).
losses = [lossBefore(step), lossAfter(step)].
after = values(updatedScores(step)).
```

The starting errors are 3, 2, 2 and 2. Half the sum of their squares is 10.5. With this learning rate, the new loss is 3.1171875. The first score falls to 3.6875. The result carries updated parameters. The original model file stays unchanged.

**Try a change.** Increase the rate to `1 / 2`. A larger step can overshoot. Compare the two losses before accepting an update. Then see [how three steps fit together](playground.html#neural/fit.ebo).

## Trace a derivative

```ebo program score
input = frame(load("./neural/frame.ebo")).
scores = scoreFrame(input).
upstream = keyed(keys(scores), [1, 2, 3, 4]).
back = framePullback(input, upstream).
parameters = values(parameterGradients(back)).
features = values(featureGradients(back)).
```

A **pullback** takes a sensitivity at each output and works backwards. Here the four numbers say how much each prediction matters. Their sum, 10, is the sensitivity to the shared bias. The two feature weights have sensitivities 10 and 11. These derivatives concern numerical inputs. Deleting a graph fact is a [separate operation](neural.html#follow-a-correction).

## Know which device ran

The examples here use the browser CPU. The [native example](playground.html#neural/device.ebo) can also run on a supported Mac using Metal. The native default is `--device auto`, which allows a reported CPU fallback, or `--device metal` to require Metal. Inspect the [device receipt](#device-selection-and-receipts) for what actually ran and the independent CPU comparison.

Forward scoring needs a model. Returning gradients also needs permission for the named route. A frame cannot grant itself that permission. The [settings guide](playground.html#models) explains which permissions the playground supplies.

## Trade computation for activation memory

```ebo
...std::prelude.
{ recompute, gradient } = std::diff.
{ tanh, square } = std::math.
{ toList } = std::tensor.
layer(x) = tanh(square(x) + x).
block(x) = recompute(layer, x).
loss(x) = sum(block(block(x))).
result = toList(gradient(loss, Float64[0.5, -1, 2])).
```

Replace `recompute(layer, x)` with `layer(x)` and compare the gradient. The first entry is about 1.07209 either way. A checkpoint keeps the boundary value and recomputes internal activations during differentiation. Use a pure module-level function on one tensor. Nested derivatives and batches use the ordinary inner tape. Records and multiple active inputs need an ordinary call. This operation does not save a training session to disk.

## Contract two RDF relations on a device

In [the task example](https://github.com/lyxsus/ebo/blob/main/integration/platform/m47.ebo), `work()` returns a pair of incidence matrices sharing the task axis. The first records ownership, the second tags. The result counts distinct intermediate tasks for each person and tag. Ada has two review tasks and one urgent task. Bo has one urgent task.

```sh
ebo device accelerate integration/platform/m47.ebo work --device auto
ebo device accelerate integration/platform/m47.ebo work --device metal
ebo device accelerate integration/platform/m47.ebo work --device xla-cpu --stablehlo tasks.mlir
ebo device accelerate integration/platform/m47.ebo work --device cuda
ebo device accelerate integration/platform/m47.ebo work --device tpu
ebo run --select proof integration/platform/m47.ebo
```

The Metal path uses the native Rust backend. XLA targets require a Python environment with JAX and the matching device backend. Set `EBO_PYTHON` to its Python executable. The isolated bridge receives dimensions and binary matrices. JAX compiles an int32 dot product and the bridge checks output placement. The optional StableHLO file must be new. A CPU lowering verifies the operation on CPU only.

Both input relations must be nonempty in shape with entries zero or one. Each matrix is limited to 2²⁰ cells and the contraction to 2²⁴ products. This keeps integer sums exact on the float32 Metal path. Ebo checks axis identities and compares every result cell with the exact CPU planner. Request `proof` separately for RDF witnesses.

Explicit targets fail when unavailable. Auto tries Metal on macOS for at least 2²⁰ products and combined input density of 25% or more, with CPU fallback. This is an initial heuristic. Compare requested, planned and actual devices. Dispatch time includes buffer preparation and any XLA subprocess startup and compilation. The verification run adds CPU work. No persistent residency is assumed.

## Run the task graph on another device

```sh
ebo device compare integration/platform/m47.ebo work cpu,metal,xla-cpu 3
ebo device accelerate integration/platform/m47.ebo reversed --device webgpu > tasks.html
```

Choose installed targets. CUDA and TPU use the same explicit JAX path via `cuda` and `tpu`. Compare checks every cell against the exact CPU join and every axis across samples. It reports first dispatch and upper median in nanoseconds. Metal reuses buffers within the process. XLA timings include starting Python per dispatch. Avoid reading these as isolated kernel timings.

Open tasks.html locally in a WebGPU browser. The exported page contains the input matrices, RDF keys and reference counts. Keep it private when those facts are sensitive. It contracts tags through task IDs to owners, checks the result and renders keys and counts. A missing adapter fails visibly. Generating HTML alone does not exercise the device.
