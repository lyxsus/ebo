# M27 · Forward and reverse differentiation

Run [the tied-row example](../examples/training/gradients.ebo) with

```sh
cargo run -p ebo-cli --locked -- run --checked --select test examples/training/gradients.ebo
```

```ebo
X = Float64[[1, 2], [3, 4], [5, 6]].
model(p) = gather(X, [1, 0, 1]) @ p[0] + p[1].
loss(p) = mean(square(model(p))).
p0 = [Float64[[1, 0], [0, 2]], Float64[0.5, -0.5]].
result = valueAndGrad(loss, p0).
```

The loss is 25.25. Row 1 contributes twice. The gradient has the same
structure as the input, a weight matrix followed by a bias vector.
The example also checks that the inner product of a tangent and output
seed equals the inner product of the corresponding input direction and
cotangent. Both sides give 119.

| Call | Result |
| --- | --- |
| `gradient(f)(x)` or `gradient(f, x)` | Gradient of a scalar output with respect to x |
| `valueAndGrad(f, x)` | Pair [scalar value, gradient] from one primal evaluation |
| `jvp(f, x, dx)` | Output tangent J dx given an input direction |
| `vjp(f, x, dy)` | Input cotangent Jᵀ dy given an output seed |
| `stopGradient(x)` | The same numerical value detached from the current trace |

Use a unary function. Capture fixed arguments in a closure or pass a
nested list or [named record](../examples/training/records.ebo) of parameters.
Leaves can be Float32 or Float64 arrays,
including keyed axes, or real scalars. Exact scalar arguments start in
Float64. A numeric literal combined with a tracked operand inherits its
precision. Floating operands with incompatible dtypes fail. Directions
and cotangents match the full tree structure, field names, dtype, dimensions and
key sets of the relevant side. Axis keys may arrive in a different order.

## How the derivative works

Each input occurrence gets its own variable. Repeated reads of one
variable share it. Supplying two equal inputs still defines two independent
coordinates. Reusing a result accumulates all incoming contributions.
Disconnected leaves receive zero. Reverse broadcasting sums expanded
positions. A gather reverses into a scatter-add. Routes record permutations
and are transposed on the way back, preserving the original axis keys.
The graph is local to the derivative call. Its nodes record rounded
primal values and references to earlier nodes. Forward and reverse
traversals use the same local derivatives and skip paths disconnected
from the requested inputs or outputs.

Supported paths include arithmetic, powers, matrix products with batch
broadcasting, views, indexing, gather, scatter-add, concatenation, chunk,
slicing, transpose, diagonal construction, sum, mean, norm, exp, log, sin,
cos, tanh, sigmoid, erf, square root, ReLU, GELU, SiLU, last-axis softmax,
RMSNorm and LayerNorm. The derivative follows the smooth real operation at
the computed values. Rounding itself is outside that derivative. A detached
row maximum stabilizes softmax. Normalization requires positive epsilon.

An active comparison, unsupported kernel, singular derivative, nonfinite
value, distinct paths tied at max, or ReLU at zero fails with a diagnostic.
Indices and keys are fixed. Integer codes, decomposition derivatives and
observations made inside differentiation stay outside this interface.
A [packed projection](affine.md) can carry gradients into earlier layers
and adapters. Explicit `--device metal` dispatches eligible Float32 dense
matrix products and packed affine contractions in the primal and their
derivatives. The tape, Float64 work, elementwise operations, reductions and
optimizer remain on the host. `--device auto` allows a reported CPU fallback.

Arrays and traces are bounded by the [memory limit](../website/guides/cli.md):
each dense array may hold the limit in bytes divided by 8 cells, and the
combined outer and chunk traces share a budget of the same size, including
route entries. Put `--gradient-cells N` before the command to set the trace
budget. Each arena holds N / 256 nodes, and at least 65,536. A failure returns
no partial gradient. For row
means, [batchMean](higher.md#chunked-means-and-second-derivatives) frees
each local tape and replays it only when a second derivative is requested.

## Independent check

```sh
cargo build --locked -p ebo-cli
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo autodiff
```

The comparison uses frozen PyTorch CPU references. It checks two precisions, direction
and pullback, the scalarized loss and gradient, the adjoint identity,
and centered directional differences in Float64. This is bounded numerical
agreement. It does not certify arbitrary rewrites.

For derivatives of derivatives and differentiable linear solves, see [M28](higher.md).
