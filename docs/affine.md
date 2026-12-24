# Native four-bit affine weights

The [small projection](../examples/training/affine.ebo) needs no download.
Its packed row contains codes 0 through 15 repeated four times. With a
scale of −0.5 and an offset of 2 the sum is −112. A cotangent of 2 gives
input derivatives 4 and −11 at positions 0 and 15. The example also checks
that a zero-initialized low-rank branch can start learning.

```sh
cargo build --release --locked -p ebo-cli
target/release/ebo run --checked --json --device cpu --select test examples/training/affine.ebo
```

## Use a checkpoint without changing its weights

For an archive next to your Ebo entry file, select the three tensors of
each projection. The path resolves relative to that file.

```ebo
...std::prelude.
...std::nn::prelude.
...std::diff.
w = src::"./model.safetensors".
q = quantizedWeight(w::"proj.weight", w::"proj.scales",
                    offsets: w::"proj.biases", groupSize:64).
projectQ(x) = linear(x,q).
pullback(x,dy) = vjp(projectQ,x,dy).
adapt(x,p) = lora(x,q,p[0],p[1],1).
```

`biases:` is an alias for `offsets:`. Supply exactly one. The offset
belongs to every weight in the group. A separate output bias would be
added **after** the projection. The layout follows the MLX
[affine format](https://ml-explore.github.io/mlx/build/html/python/_autosummary/mlx.core.quantize.html)
and [transposed packed multiplication](https://ml-explore.github.io/mlx/build/html/python/_autosummary/mlx.core.quantized_matmul.html).

| Field | Physical type | Shape for a logical matrix W[out,in] |
| --- | --- | --- |
| `q::codes` | UInt32 | [out, in / 8] |
| `q::scales` | Float32, Float16 or BFloat16 | [out, in / groupSize] |
| `q::offsets` | Same as scales | [out, in / groupSize] |
| `q::axes` | Positional extents or key lists | [out, in] |

Both extents are positive. The input width must be a multiple of the group size (32 or 64).
In each little-endian word the first code occupies the low four bits.
For output row `r` and column `j`, the group index is `floor(j/groupSize)`
and the code is `(words[r,floor(j/8)] >> (4*(j%8))) & 15`.
Ebo computes `W[r,j] = code * scale + offset` in Float32. Negative and
zero scales are legal. Metadata and reconstructed endpoints must be
finite. `q::dtype` is `"UInt4"`, `q::storageDtype` is `"UInt32"` and
`q::groupSize` is 32 or 64. Use `axes:` to restore keyed layouts.
`q::pin` covers the layout, axes and identities of all three raw tensors.
Use `model:q` on the [optimizer](training.md) to reject training restores
against a different frozen model.

`linear(x,q)` contracts the last Float32 input axis with the input of W.
The CPU loop decodes one group of weights at a time. The Metal kernel reads the
packed words and group parameters directly. Both implement the reverse
contraction without allocating the unpacked transpose. Input gradients,
JVPs, Hessian actions and gradients of the two low-rank factors flow
through a frozen base. Integer codes and metadata stay fixed. Use
`gather(q,ids)` for positional embedding rows, including repeated IDs.
A keyed input to `linear` is aligned to the logical input keys and its
pullback is mapped back to the input order.

`dequantize(q)` and `mergeLora` request a dense matrix. The dense array
limit, set by the memory limit, still applies to these, the input, the output and adapter
intermediates. A single packed product allows at most 2³¹ scalar products.
To train on more rows use [batchMean](higher.md#chunked-means-and-second-derivatives).
The packed base may exceed the dense limit. The host keeps the archive
snapshot, original metadata and a Float32 pair per group. Metal reads the
codes from that snapshot and copies the pairs on first use. Codes that do not
come from a file, or are not aligned to four bytes, are copied as well. Neither path requires
Python, a temporary unpacked checkpoint or a call to MLX.

### Replacing a tiled projection

Leave the packed words as UInt32 and keep the original scale and offset
tensors. A host that also supplies `x`, `a`, `b`, `dy` and a one-element
Float32 `scale` tensor can evaluate all four results in a single Ebo call.

```ebo
...std::prelude.
...std::diff.
...std::nn::prelude.
inputs = src::"./input.safetensors".
base = quantizedWeight(inputs::words, inputs::scales, offsets:inputs::biases, groupSize:64).
point = [inputs::x, inputs::a, inputs::b].
projectQ(p) = lora(p[0], base, p[1], p[2], inputs::scale[0]).
pull = vjp(projectQ, point, inputs::dy).
answer = [projectQ(point), pull[0], pull[1], pull[2]].
```

The outputs are `y`, `dx`, `dA` and `dB`. The adapter convention is
`A[in,rank]` and `B[rank,out]`. Group offsets and the adapter scale
are independent. A [resident evaluator](sessions.md#resident-execution)
can bind the three frozen arrays directly from a model archive and receive
new activations and cotangents by observation.

The ordinary `run --json` report previews a tensor. For small comparisons,
add `values = map(t => toList(t), answer).` and select `values`. For a
larger application, send the tensors themselves through a session. Its
wire format includes the full shape, dtype and base64-encoded bytes.

## Encode new weights

A capability probe needs at least one complete group. A 1-by-2 matrix
will produce an N005 dimension error even when the feature is available.
This one-group probe returns `[[1, 8], [1, 1], [128]]`.

```ebo
...std::prelude.
...std::nn::prelude.
...std::types::{Int4}.
W: Float32[1,64] = [map(i => 2, arange(64))].
x: Float32[64] = map(i => 1, arange(64)).
q = quantize(W, Int4, groupSize:64).
test = [shapeOf(q::codes), shapeOf(q::scales), toList(linear(x,q))].
```

For a general matrix the training API also offers explicit rounding and a
surrogate backward rule.

```ebo
q = quantize(W, Int4, groupSize:64).
gpuTies = quantize(W, UInt4, groupSize:64, rounding:"nearestAway").
simulate(w) = fakeQuantize(w, Int4, groupSize:64, backward:"straightThrough").
```

In explicit mode open `std::nn` and select `Int4` or `UInt4` from
`std::types`. With `groupSize:64` these spellings choose the same unsigned
affine layout. Input metadata keeps the matrix's floating dtype.
For each group the encoder anchors the larger-magnitude endpoint
(upper on ties), floors the initial step magnitude at 1e−7 and adjusts
the signed step to represent zero where possible. Codes are clipped to
[0,15]. Half ties round to even by default. `"nearestAway"` rounds them
away from zero. The choice applies to both scale adjustment and code
selection. The same choice runs identically when the projection device
changes. In the test fixture the first policy matched MLX CPU and the
second matched MLX Metal. When reproducing an existing checkpoint, load
its stored bytes directly.

Omitting `groupSize` keeps the [symmetric per-row profile](adapters.md).
The `ebo model quantize` file conversion command still writes the separate
INT8 decoder format. The affine path covers group-32 and group-64 four-bit matrices.
It has no assumptions about tokenizer vocabulary, RoPE, a model's hybrid
layers, or the availability of a complete decoder for that architecture.

## What ran

`--device cpu` is portable. Choose `--device metal` on a Mac with a live
Metal device or `--device auto` to allow a reported fallback. Read the
`tensorKernels` report under `device` with `--json`. `packedProducts`
includes forward and reverse calls. `packedUploads` counts first uploads
of packed handles. `cpuProducts` and `metalProducts` cover projection and
dense derivative matrix kernels. They exclude elementwise arithmetic,
attention inside the inference engine and other host work.
`peakMetalScratchBytes` measures the largest sum of temporary Metal
buffer allocations in one such dispatch, excluding resident model handles.

See [Qwen3 generation](transformers.md#four-bit-qwen3-and-chunked-prefill)
for a full decoder, [resident evaluation](sessions.md#resident-execution)
for handle reuse and [cross-checks](../conformance/README.md#packed-weights-chunked-differentiation-and-resident-execution)
for exact packing, derivative and replay tests.

## M32 · Local sharded models

In an unpackaged local program, select an index as a single namespace.

```text
weights = src::"./model.safetensors.index.json".
embedding = weights::"model.embed_tokens.weight".
```

The host checks the complete weight_map against shard headers, confines each
filename to the project and includes shard hashes in the source identity.
The regular filesystem host snapshots all files at link time. Tensor views
share the file-backed snapshots. Pages are loaded on demand by the OS.
Allow temporary disk space for the checkpoint. No combined model is allocated.
Package locks and remote acquisition do not expand index dependencies.
