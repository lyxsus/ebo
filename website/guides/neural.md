# Send a prediction with its context

Bo has one paper about graphs and two about logic. A scorer gives a point for each graphs match and two for each logic match. So Bo earns five points. For another process to reproduce this answer, it needs to know which number means which topic and whose row it received.

## Read a message

A **frame** is a numerical message with labels. Its header records the axes, the snapshot, the numerical format and the model request. A mask marks the rows in use.

```ebo program score
input = frame(load("./neural/frame.ebo")).
prediction = scoreFrame(input).
scores = values(prediction).
```

Read the four scores in reviewer order. Bo gets 5. Cy, Di and Eli each get 3. The example supplies the small **Scorer + gradients** model. Open the [full walkthrough](playground.html#neural/messages.ebo) and switch the model to **None** to see where the program needs its host.

## Follow a correction

| What changed on b1 | Answer pairs | Witnesses | Bo’s counts | Score |
| --- | ---: | ---: | --- | ---: |
| Original | 7 | 9 | [1, 2] | 5 |
| Remove logic | 7 | 8 | [1, 1] | 3 |
| Also remove graphs | 6 | 7 | [0, 1] | 2 |

[Follow the edits](playground.html#neural/edits.ebo). The first correction changes the score before any answer disappears. A cache watching only the answer keys would miss it.

A prediction can also [propose a fact](playground.html#ui/hypotheses.ebo). The suggested employer remains a proposal until an authorized action accepts it. Keeping those steps separate lets a reviewer inspect what came from a person and what came from a model.

## Merge two attention results

Two workers see different tokens. Their local answers are 2 and 8. Is the combined answer 5? Only if the two groups carry the same total weight, sometimes called **mass**.

<!--visual:pool-->

With masses 3 and 1, the result is `(3 × 2 + 1 × 8) / 4 = 3.5`. A sender can include its mass alongside its mean. That shortcut assumes disjoint inputs and the same attention question. See [the numeric pool](playground.html#pool) and [what goes wrong with rounding](playground.html#neural/rounding.ebo).

For the return trip, see [how gradients reach a model](accelerator.html). For the message layout and checks, open the [wire contract](#version-1-wire-contract).
