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
then the input axes, including key order. For nested lists, each output leaf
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
coordinates, 4,096 blocks and 1,048,576 total entries. The trace budget
applies too. Each basis sweep reuses the same primal evaluation.

```ebo
step(rate)(x, i) = x - rate * gradient(z => z*z/2, x).
last(rate) = fold(2, 3, step(rate)).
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

## Independent check

```sh
cargo build --locked -p ebo-cli
uv run --locked --group inference python -m conformance.compare_higher target/debug/ebo
```

The Python check compares two precisions against PyTorch CPU on repeated
gathers, softmax, activations, matrix products, and solves. It checks full
Jacobians, Hessians, directional products and two learning-rate derivatives
through a three-step fold.
