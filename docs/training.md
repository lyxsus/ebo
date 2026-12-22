# M29 · Training and checkpointed optimizers

Run the [four-example classifier](../examples/training/fit.ebo).

```sh
cargo run --locked -p ebo-cli -- run --checked --select test examples/training/fit.ebo
```

The output contains two held-out losses, the resumed step and a comparison
of the full binary checkpoints. With the supplied CPU example these are
approximately 0.69315, 0.10372, 8 and true. The two validation points are
distinct from the four training points. This tiny deterministic regression
checks the training mechanics. It gives no estimate of model quality on
a real distribution.

## A training loop

```ebo
p0 = [Float64[[0,0],[0,0]], Float64[0,0]].
X = Float64[[-2,-1], [-1,-2], [1,2], [2,1]].
labels = Int64[0,0,1,1].
loss(p) = crossEntropy(X @ p[0] + p[1], labels).
initial = adamw(p0, rate: 0.08, decay: 0.01, rng: random(42), data: [X,labels]).
update(state, i) = adamw(state, gradient(loss, state::params)).
trained = iterate(initial, 8, update).
```

A parameter is a concrete finite Float32 or Float64 scalar or tensor,
including keyed tensors. Combine parameters into nested nonempty lists or
[named records](../examples/training/records.ebo).
Only the values placed in this tree are trainable. A gradient must match
its structure, precision, shapes and key sets. Permuted keys are realigned.
Neither singleton broadcasting nor an implicit dtype change is legal.
One state may hold up to 1,048,576 trainable elements.

`crossEntropy(logits, labels)` uses a detached row maximum and log-sum-exp
along the last dimension. Supply logits directly. It returns the mean over
all leading coordinates. A vector takes one zero-based integer target.
An array takes a matching nested list or integer tensor. A keyed class
axis takes RDF class keys. Use positional batch axes with labels in that
order. The loss supports [higher derivatives](higher.md).

| Constructor | Options and defaults |
| --- | --- |
| `sgd(p)` | `rate: 0.01, momentum: 0, decay: 0` |
| `adamw(p)` | `rate: 0.001, beta1: 0.9, beta2: 0.999, epsilon: 0.00000001, decay: 0` |
| Both | `rng: random(0)`, optional `model` and `data` pins |

`sgd(state, gradients)` updates a velocity from the gradient plus coupled
weight decay. `adamw(state, gradients)` uses bias-corrected moments with
epsilon outside the square root and decoupled weight decay. Rates and
epsilon must be positive. Decay must be nonnegative. Momentum and betas
are in [0, 1). The CPU implementation computes intermediates in Float64
and rounds each stored moment and parameter to its leaf precision.
The input state remains unchanged.

Inspect `state::params`, `state::first`, `state::second`, `state::rate`,
`state::step`, `state::algorithm` and `state::pin`. For SGD the first
buffer is velocity and the second stays zero. `state::rng` is the root
stream split by the completed step count. Split it again for named uses.
Re-reading the same state gives the same draws. A restarted loop's local
index begins at zero, so use `state::step` for absolute scheduling.
`iterate(batches, initial, update)` with a list and optimizer supplies each
item as the second argument in list order. Either form accepts at most
4,096 steps per call. For derivatives through an update, express the
step as [arithmetic on tracked values](higher.md). Optimizer storage
itself requires concrete values.

## Portable restart

```ebo
mid = iterate(initial, 4, update).
saved = trainingCheckpoint(mid).
restart = restoreTraining(initial, saved).
resumed = iterate(restart, 4, update).
```

The checkpoint is a Bytes value. A host can transfer `toBase64(saved)`
and supply the string in a [Bytes observation](sessions.md). Put the
producer and receiver bindings in the same linked program before saving.

```ebo
outgoing = toBase64(saved).
incoming = restoreTraining(initial, observe("restart", Bytes)).
final = iterate(incoming, 4, update).
answer = toBase64(trainingCheckpoint(final)).
```

Select `outgoing` with `ebo run --json --checked --select outgoing`.
Start a session selecting `answer` and supply the string to the pending
request with a fresh host grant. Rebuilding the initial template validates
the expected dependencies. No preceding training updates are replayed to
restore the optimizer. An enclosing session retains its own receipt log.

The `ebo-opt/1/cpu-le` record contains a version marker, initial-state
fingerprint, little-endian step counter, parameters and two buffers per
leaf in tree order and little-endian leaf precision, then an integrity
digest. The initial template fixes all lengths, keys, dtypes and shapes.
The fingerprint covers the linked program, initial values, numerical
profile, optimizer configuration, root stream and supplied data/model
pins. Explicitly pass any external inputs whose changes should invalidate
training, or pass their independently verified revisions. The engine
cannot infer future batches or mutable host data from a closure.
Matching the digest detects accidental corruption. Trust in checkpoint
origins and authorization remain host responsibilities.

## Named parameters and serving

The [Atlas model](../integration/atlas/neural/model.ebo) uses
`(first: (weights: w1), second: (weights: w2))`. Every tensor and optimizer
buffer keeps that path. Reorder the fields without changing their names
and the tree still aligns. Renaming a field changes the contract. Tangents,
gradients and checkpoints check the same structure. Keys on tensor axes
remain distinct from parameter field names.

Use `modelBundle(params, contract, provenance: data)` for inference.
`modelInfo(bytes)` reads inert metadata. `restoreModel(template, contract, bytes)`
checks the expected parameter names, layout, key order, contract and
integrity before reconstructing parameters. The caller supplies the code.
Use `moduleRevision(resource)` in a contract to pin the linked source closure.
The host must decide which code, data and preprocessing it trusts.

`ebo model export` writes an importable Ebo module to standard output.
`ebo model inspect` prints JSON. A serving artifact carries neither
optimizer state nor authority. For continued training use the optimizer
checkpoint above. [Run the export and public consumer](../integration/atlas/README.md#export-and-use-the-public-api).

## Verification

```sh
cargo test --locked -p ebo-cli --test training
cargo build --locked -p ebo-cli
uv run --locked --group inference python -m conformance.compare_training target/debug/ebo
```

The comparison checks all intermediate losses, parameters, gradients
and moment buffers on two precisions and two optimizers. Integration
tests restore randomized training in separate CLI invocations and reject
incompatible inputs, malformed bytes, invalid indices and singular
hyperparameters.
