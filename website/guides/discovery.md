# How much information does a caller need?

Imagine sending the behavior of a randomly chosen function to another machine. It only needs to tell you how often the answer is one. One number per input sounds sufficient. Now ask the receiver to call the **same function twice**.

## Two boxes of functions

```ebo
same(x) = x.
flip(x) = 1 - x.
zero(x) = 0.
one(x) = 1.
a = uniform([same, flip]).
b = uniform([zero, one]).
once(box) = expectation(box, f => f(0)).
twice(box) = expectation(box, f => f(f(0))).
answers = [[once(a), once(b)], [twice(a), twice(b)]].
```

Both first answers are `1/2`. After two calls the first box gives `0` and the second gives `1/2`. Doing nothing twice leaves zero alone. Flipping twice takes it back to zero. A constant function still returns its constant.

**Try a change.** Start the inner call in `twice` at 1. The first box now gives 1. The second still gives `1/2`. Picking a fresh function for each call would erase this distinction. [Inspect the shared choice and its gradients](playground.html#neural/shared-choice.ebo).

## Find a missing coordinate

For these four functions you can keep the chance of returning one on input 0, the chance on input 1, and the chance of returning one on **both** inputs. The third number captures the correlation. It distinguishes two sets of choices that have identical one-call probabilities.

For a finite set of possible choices, write one column per choice and one row per observation. Each cell is the observation for that choice. For a mixture, the row’s weighted sum gives the requested expectation.

Stack a row of ones above that matrix. Its rank counts the independent rows. Subtract one because a normalized mixture already sums to one. That gives the minimum number of **linear measurements** needed for exact recovery over all such mixtures.

## Why this matters for RDF

[Try the employer example](playground.html#compiler/rank.ebo). Two mixtures have identical probabilities for each assertion. Their chances of showing exactly three materialized employers are 1 and 0. The difference is in which assertions occur together.

A dimension count alone says nothing about bytes, rounding or execution time. [Compare physical layouts](packing.html) when those costs matter.
