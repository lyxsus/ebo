# M30 · LoRA and quantized training

```sh
cargo run --locked -p ebo-cli -- run --checked --select test examples/training/adapters.ebo
cargo run --locked -p ebo-cli -- run --checked --select test examples/training/causal.ebo
```

The [classifier](../examples/training/adapters.ebo) compares two ways to
change a quantized model. The [causal Transformer](../examples/training/causal.ebo)
learns query and readout adapters in a one-head block with RMS normalization,
causal attention, residual paths and a GELU feed-forward layer. The example
uses a three-token cycle to exercise the training path. Its validation
sequence starts at a different token and uses the same transition rule.

## Frozen weights and adapters

```ebo
W = Float64[[0.75,0.32], [-0.23,-0.92]].
base = freeze(quantize(W, Int4)).
initial = loraInit(base, rank: 1, rng: random(42)).
predict(x,p) = lora(x, base, p[0], p[1], 1).
```

Use a weight W with shape [out, in]. `linear(x, W)` contracts the last
input axis against the last weight axis. Supply a Float32/Float64 matrix
for LoRA or a packed weight for QLoRA. The symmetric
reference unpacks the frozen matrix. [Group-64 affine weights](affine.md)
stay packed through CPU and Metal projection and its input derivative.
Both preserve the original packed bytes.

`lora(x, W, A, B, scale)` adds `scale * ((x @ A) @ B)` to that linear map.
A has shape [in, rank] and B has shape [rank, out]. The scale is a scalar
multiplier. If a paper uses α/rank, pass the quotient explicitly.
`loraInit` requires a rank from 1 through min(in, out) and an explicit
stream. It returns [A, B] with keyed normal draws divided by √in for A
and zeros for B. It inherits the weight precision and feature axes.
A starts with zero gradient when B is zero. B can have a learning signal
immediately. Keep both paths for mixed derivatives.

Put only [A, B] in the [optimizer](training.md) and pass `model: base` to
pin it. Gradients still propagate into earlier layers through a frozen
projection. `freeze(x)` detaches the current numerical value. An explicit
new optimizer over a detached floating value makes a new trainable copy.
Packed integers cannot be optimizer parameters.

`mergeLora(W,A,B,scale)` returns a floating matrix for inference. Compare
within a numerical tolerance because merging changes reduction order.
Packing this merged matrix again introduces a new quantization error.

## Symmetric storage

`quantize(W, Int4)` and `quantize(W, Int8)` use symmetric per-output-row
scales. For each nonzero row divide its maximum absolute value by 7 or
127, bounding a tiny result below by the smallest positive representable
scale. Store scale 1 for zero rows. Round the scaled input to the nearest
integer with half ties away from zero and clamp symmetrically. Store the
signed codes in [Ebo's packed format](binary.md) in row-major order.
Rows do not introduce padding. Three by three Int4 uses five bytes of
codes, plus the scales and metadata. This profile uses uniform signed
integers. It does not implement NF4 or double quantization.

Use `q::codes`, `q::scales`, `q::axes`, `q::dtype` and `q::pin` for inspection.
For example,

```ebo
reloaded = quantizedWeight(base::codes, base::scales, axes: base::axes).
restored = dequantize(reloaded).
```

The constructor checks shape, bit width, symmetric code range, scales
and finiteness. The metadata carries key order separately from packed
bytes. On a positional matrix the axes option may be omitted. The
model fingerprint covers codes, shape, precision, scales and axes.

## Quantization-aware training

```ebo
simulate(w) = fakeQuantize(w, Int4, backward: "straightThrough").
loss(w) = crossEntropy(linear(X, simulate(w)), labels).
step(s,i) = adamw(s, gradient(loss,s::params)).
trained = iterate(adamw(W, rate: 0.1), 24, step).
deployed = quantize(trained::params, Int4).
```

Keep floating shadow parameters in the optimizer. Each pass recomputes
the packed codes and scales, then uses the exact unpacked forward value.
`backward: "straightThrough"` chooses an identity surrogate for this entire
operation, including scale selection. `backward: "zero"` disconnects it.
The backward policy is required. A direct active call to `quantize` fails.
Higher derivatives through the surrogate describe the chosen rule.
Finite differences of the discrete function generally disagree with it.

## Differentiating causal attention

`causalSoftmax(scores)` uses square final axes and the inclusive lower
triangle. The expression `softmax(causalMask(scores))` also follows this
rule in a differentiated program. A row maximum is taken only over
visible entries. The implementation masks before subtracting and again
after exponentiating. Future tokens receive no probability or derivative
even if a masked logit exceeds all visible scores.

## Verification

```sh
cargo test --locked -p ebo-cli --test adapters
cargo build --locked -p ebo-cli
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo adapters
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo causal_training
```

Frozen independent PyTorch CPU results check raw packed bytes, predictions,
input and adapter gradients, merged weights, resumed and surrogate
updates. The causal check compares the two losses, four matrices,
gradients and AdamW moments at initialization and after each of 32 steps.
These are CPU correctness checks at small sizes. Existing Metal inference
and graph-training checks cover their own kernels only.
