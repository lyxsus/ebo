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

The examples here use the browser CPU. The [native example](playground.html#neural/device.ebo) can also run on a supported Mac using Metal. Choose `--device auto` to allow CPU fallback, or `--device metal` to require Metal. Inspect the [device receipt](#device-selection-and-receipts) for what actually ran and the independent CPU comparison.

Forward scoring needs a model. Returning gradients also needs permission for the named route. A frame cannot grant itself that permission. The [settings guide](playground.html#models) explains which permissions the playground supplies.

## Trade computation for activation memory

```ebo
...std::prelude.
{ checkpoint, gradient } = std::diff.
{ tanh, square } = std::math.
{ toList } = std::tensor.
layer(x) = tanh(square(x) + x).
block(x) = checkpoint(layer, x).
loss(x) = sum(block(block(x))).
result = toList(gradient(loss, Float64[0.5, -1, 2])).
```

Replace `checkpoint(layer, x)` with `layer(x)` and compare the gradient. The first entry is about 1.07209 either way. A checkpoint keeps the boundary value and recomputes internal activations during differentiation. Use a pure module-level function on one tensor. Nested derivatives and batches use the ordinary inner tape. Records and multiple active inputs need an ordinary call. This operation does not save a training session to disk.
