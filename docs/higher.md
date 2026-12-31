# M28 · Higher-order differentiation

[The adapter example](../examples/training/higher.ebo) exposes the effect of
dropping a branch whose forward value is zero. Run it with

```sh
cargo run --locked -p ebo-cli -- run --checked --select test examples/training/higher.ebo
```

```ebo
loss(p) = (6 + 3 * p[0] * p[1]) ^ 2 / 2.
p0 = Float64[1, 0].
g = gradient(loss).
H = hessian(loss).
action = hvp(loss, p0, Float64[2, 3]).
step(rate, p) = p - rate * g(p).
after(rate) = loss(step(rate, p0)).
sensitivity = gradient(after)(0).
```

The loss is 18. The gradient is [0, 18] and the mixed second derivative is
18. The Hessian rows are [0, 18] and [18, 9]. Applying it to [2, 3] gives
[54, 63]. Changing the learning rate at zero changes the loss with slope
−324. An optimizer that drops the adapter loses each of these signals.

## Derivative values

`gradient`, `jacobian` and `hessian` return unary functions. Use `jacobian(f, x)`
or `jacobian(f)(x)`. A dense Jacobian block concatenates the output axes and
then the input axes, including key order. For nested lists and records, each output leaf
contains an input tree of such blocks. A scalar-to-scalar block is a scalar.
Hessians are Jacobians of gradients. The underlying [differentiation
rules](autodiff.md) apply to nested calls. For example,

```ebo
cube(x) = x * x * x.
third = gradient(gradient(gradient(cube)))(2).
```

gives 6. Each nested derivative creates independent formal inputs. Outer
variables used in the body remain visible to the enclosing derivative.
For `g(x) = gradient(y => x * y)(x).`, the derivative of g is 1. Inner
and outer x happen to be equal at the call but the captured coefficient
is held fixed in the partial derivative. The result retains its dependence
on the outer x. `stopGradient` disconnects all enclosing traces.

The derivative is computed by composing typed operations on the same
local trace. Integer choices, observation requests, nonfinite results
and unsupported operations keep their [M27 boundaries](autodiff.md).
Derivative functions and traces are process-local. Saving arbitrary
closure graphs as source is outside this interface.

## Optimization

`hvp(f, x, d)` computes `jvp(gradient(f), x, d)` directly. Use this when a
full matrix would be wasteful. Materialization is bounded to 1,024 output
coordinates, 4,096 blocks and as many total entries as one array may hold. The trace budget
applies too. Each basis sweep reuses the same primal evaluation.

```ebo
step(rate)(x, i) = x - rate * gradient(z => z*z/2, x).
last(rate) = iterate(2, 3, step(rate)).
slope = gradient(last)(0.25).
curvature = gradient(gradient(last))(0.25).
```

This unrolls three updates and gives −3.375 and 9. Memory grows with the
unrolled program. For Newton steps, `solve(hessian(loss, w), gradient(loss, w))`
uses the [checked square solver](numerical.md). On the full-rank branch the
rule differentiates A Y = B. The tangent solves A dY = dB − dA Y. The
pullback solves Aᵀ λ = seed and returns −λ Yᵀ and λ. Keyed right-hand sides
are aligned by a reversible route. Rank, the cutoff and SVD factors are
outside the derivative. Singular systems fail.

## Chunked means and second derivatives

[The five-row example](../examples/training/batched.ebo) trains on windows
of 2, 2 and 1 rows, then differentiates through an update.

```sh
cargo run --locked -p ebo-cli -- run --checked --json --device cpu --select test examples/training/batched.ebo
```

```ebo
loss(p,d) = mean(square(p::w * d::x + p::bias - d::y)) / 2.
objective(p) = batchMean(loss, p, rows, chunkSize:2).
vg = valueAndGrad(objective, initial).
direction = hvp(objective, initial, (w:3, bias:5)).
```

`batchMean` is in `std::diff`. Its first input is a declared module-level
binary function of parameters and a chunk of rows. Use an ordinary function
to bind the data and chunk size for `gradient`, `jvp`, `vjp`, `hvp` or
`valueAndGrad`. Parameters can be records or lists. A leaf used twice
contributes twice. Constants passed alongside a differentiable value stay
fixed. Include every differentiable input in the parameters. Use a separate
observation to supply fixed input before tracing the loss.

The last input is a fixed tensor, or a record or list of fixed tensors
with one shared nonempty first axis. Keyed fields align by row identity
before slicing. Mismatched keys, unequal lengths, mixed positional/keyed
row axes, a non-scalar loss or changed output dtype fail. A fixed archive
input can exceed the dense array limit if every requested slice and
intermediate fits. A call accepts up to 65,536 chunks, with positive
`chunkSize`. Chunk schedulers cannot nest.

**The reduction defines the objective.** For a chunk C of N total rows,
the contribution is `(count(C)/N) * loss(p,C)`. Sum those contributions
in row order, accumulating scalar and derivative components in Float64
then rounding to their declared precisions. For a separable row mean
changing chunk size preserves the mathematical objective. Differences in
floating-point reduction order remain observable. For a contrastive loss,
a normalization over all rows or a mean over variable counts of unmasked
items, the mean of chunk means can change the objective. Compute global
statistics explicitly before using this operation. Optimizer updates
belong **after** accumulating the gradient.

The outer arena stores the replay recipe and first partials. A tangent of
those partials applies the gradient's Jacobian to a direction. A pullback
applies its transpose. Both follow the declared gradient rules, including
`stopGradient`, and replay one temporary tape per chunk for all parameter
leaves together. A third
derivative through this boundary fails with a diagnostic. Ordinary
unchunked derivatives keep their existing semantics. The example returns
loss 0.8, gradient `(bias:0.8,w:1.2)`, Hessian action `(bias:14,w:48)` and
meta-gradient `(bias:0.45,w:-0.028125)`.

With `--json --device cpu` or `--json --device metal` inspect
`peakTapeCells` and `chunks` in the tensor kernel report. Cells measure
simultaneously live AD arrays and routes. These counts exclude fixed
inputs, snapshots, output arrays outside the tape, and device allocations.
`peakMetalScratchBytes` reports the largest sum of Metal buffer allocations
in any one synchronous matrix dispatch on this path. Each dispatch finishes
before the next begins. The count includes its descriptor, input and result
buffers, and the second operand for a dense product. It excludes reusable
packed weights, framework allocations and unrelated kernels. It is zero
on CPU. Unrolling more optimizer steps can still grow the outer trace. See the
[controller comparison](../conformance/README.md#packed-weights-chunked-differentiation-and-resident-execution)
for measured memory and an unchunked control.

### Controller example

The [controller module](../examples/training/meta-controller.ebo) implements one
outer optimizer step, including the derivative through a support update.
Import it next to a SafeTensors archive. The [comparison driver](../conformance/compare_batch.py)
generates a complete example with deterministic synthetic data.

```ebo
...std::prelude.
...std::nn::prelude.
controller = src::"./meta-controller.ebo".
m = src::"./examples.safetensors".
support = (x: m::sx, y: m::sy).
query = (x: m::qx, y: m::qy).
p = [m::w, m::b, m::v, m::c].
initial = adamw(p, rate: 0.01, decay: 0).
plan = (direct: false, chunkSize: 64, innerRate: 0.25, decay: 0.0005).
update = controller::step(initial, support, query, m::hypotheses, plan).
trained = update::state.
```

Each Float32 feature tensor has shape `[groups,2,8,14]`. Its mask tensor
has shape `[groups,2,4,28]`. The `[28,8]` hypothesis table contains one
indicator row for each pair of records. The parameters have shapes
`[hidden,14]`, `[hidden]`, `[1,hidden]` and `[1]`. This controller always
weights the support loss twice as much as the query loss. `update::gradients`
contains the raw outer gradient. The module adds coupled decay once to
that gradient before updating the moments. Keep the optimizer's own
decoupled decay at zero. Pass `trained` back as the next state. Save
and restore with [training checkpoints](training.md#portable-restart).

`direct: true` replaces both chunked means with one direct call per split
for small reference cases. The two paths share exactly the same loss and
inner update. `--restart` in the driver compares the bytes after five steps
with two steps followed by three in a fresh worker. It checks that the new
worker only executes the remaining chunks.

## Independent check

```sh
cargo build --locked -p ebo-cli
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo higher
```

The native check compares two precisions against frozen PyTorch CPU outputs on repeated
gathers, softmax, activations, matrix products, and solves. It checks full
Jacobians, Hessians, directional products and two learning-rate derivatives
through a three-step iteration.

## M35 · Activation replay

Run `ebo run --device cpu --json --select answer examples/training/checkpoint.ebo`.
`recompute` wraps one pure module-level unary tensor function. During
first-order differentiation only its input and output cross the boundary.
The derivative replays that layer on a temporary tape and frees it after
the forward or reverse action. Inspect peakTapeCells for the actual graph.
Nested differentiation and batchMean use the normal inner trace for
correct higher derivatives. Avoid captures and external observations.
