# Replay a controller you can inspect

A controller has a small memory. It reads an event, updates its memory and chooses how to rearrange the input. If someone sends you a faster implementation, what would convince you that it does the same thing?

A skill bundle packages a reference program, an entry program, their resources and evidence together. A **skill** in this first profile is a deterministic controller with a finite set of cases. The caller supplies the available operations and the input stream.

## Follow one event

```ebo
controller = import("./binary/controller.ebo").
start = [0, 0].
decision = controller::kernel(start, 0).
nextState = decision[0].
operations = decision[1].
```

The new state is `[0, 1]`. The operation numbers are `[2, 3, 0, 3]`. Each picks a row of a table called the **bank**. A row tells the controller which input positions to copy into the output. Four choices mean four successive selections.

**Try a change.** Replace the event `0` with `1`. You should get state `[1, 0]` and choices `[5, 2, 5, 2]`. The little program exposes the decision alone. The replay below applies its choices to real input.

## Watch a whole session

<!--visual:trace-->

The [24-event example](playground.html#skill) ends in `[0, 3]`. Open **Structured result** to inspect the plan and every step. The demo uses zeros and ones to make movement visible. The profile also admits signed 64-bit payload values.

## What exactly passed?

| Check | What you learn |
| --- | --- |
| Package | The six files have the expected contents and agree with the manifest. The archive is 9,319 bytes. |
| Transition table | Each of 4 × 4 × 4 state and event combinations has a recorded outcome. |
| Tagged inputs | Giving every position a different label exposes swaps that equal values can hide. |
| Actual replay | The original program, entry and selected plan agree at every step of your input. |

A package ID identifies content. The caller chooses which ID to trust. A program can also examine payload values, so passing a finite set of probes alone cannot certify arbitrary source code on future streams.

## Reproduce the check locally

The playground bundles the E183 teaching package and bank. It lets you change the input and budget without accepting uploaded code archives. Follow the [native replay commands](#replay-the-extracted-e183-controller) to inspect the files, verify an expected ID or simulate the evidence independently of the evaluator.

Next, ask [when it pays to store a shortcut](packing.html#choose-a-budget).
