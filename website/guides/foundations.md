# When can one expression replace another?

Two pieces of code return the same numbers. Can the compiler erase one? First ask who will use the numbers. A caller that trains a model can tell some expressions apart even when a caller that displays the answer cannot.

## Make the difference visible

```ebo
f(x) = x - stopGradient(x).
g(x) = x - x.
inputs = [-3.0, 0.0, 5.0].
values = [map(f, inputs), map(g, inputs)].
slopes = [map(gradient(f), inputs), map(gradient(g), inputs)].
```

Both lists in `values` contain three zeros. In `slopes`, the first contains three ones and the second three zeros. `stopGradient` passes its input through on the way forward. Its backward rule sends zero along that branch. For `f`, only the first occurrence of `x` contributes to the slope.

**Try a change.** Replace `stopGradient(x)` with `x`. Both backward calculations now agree too. [See the training check find a counterexample](playground.html#neural/backward.ebo).

## Apply the test to a graph

<!--visual:memory-->

A badge reports whether someone has at most one employer. Storing the badge is enough to display it again. It cannot tell whether inserting `lab` adds a second employer or repeats the first one. Allowing an edit has changed the question.

Ebo describes this idea as **contextual substitution**. Identify what the caller can observe and what they can do next. A replacement must preserve the required observations in every permitted situation. A query may have to preserve its distinct answers, every supporting witness, or the explanation after an edit. These contracts give different optimizations permission to proceed.

## What counts as evidence?

One separating input defeats a proposed replacement. Passing ten examples can suggest a better candidate. For a guarantee, check the entire declared finite domain or supply a proof that covers it. [Proof replay](proofs.html) explains how Ebo checks a certificate. [Summary discovery](checked-discovery.html) explains how a search can find the missing distinction.
