# Give the numbers names

Suppose a service sends two scores in the order **math, art**. Your weights expect **art, math**. A length check passes. The calculation runs. You get a plausible number for the wrong question.

## See a silent mistake

<!--visual:axes-->

```ebo
weights = keyed(["art", "math"], [2, 7]).
input = keyed(["math", "art"], [1, 5]).
byPosition = dot(values(weights), values(input)).
bySubject = dot(weights, align(input, keys(weights))).
```

The first result is 37. The second is 17. `values` explicitly discards the names. `align` checks the keys, their space and their snapshot, then puts the values in the requested order.

**Try a change.** Write `dot(weights, input)` directly. The refusal is useful. Now replace “art” in the input with “music”. Even reordering cannot supply the missing subject.

## Choose what a matrix product means

A reviewer can write several papers. A paper can cover several topics. Keep the paper as the common dimension so that every path from a person to a topic uses the same paper on both sides.

```ebo
:: = <https://example.org/review/>.
ctx = snapshot(load("./review.ttl"), infer: subclass).
people = [bo, cy, di, eli].
papers = [b1, b2, c1, d1, d2, e1, e2].
topics = [graphs, logic].
authors = transpose(incidence(ctx, author, papers, people)).
subjects = incidence(ctx, topic, papers, topics).
matches = contract(authors, subjects, Boolean).
paths = contract(authors, subjects, Natural).
papersEach = asNat(authors) @ asNat(anyOver(topics, subjects)).
```

Bo has matches on both topics. Counting paths gives `[1, 2]`, three matches. Collapsing the topics on each paper first leaves **two papers**. Cy also has both topics, yet only **one paper**. A two-paper policy has to preserve that distinction.

## Decide what can be optimized

[Compare four interpretations](playground.html#math/contraction.ebo), including `Provenance`, which keeps the paper and the evidence for both edges. Then [compare execution plans](playground.html#compiler/plans.ebo). A fast route that computes only membership cannot supply those explanations.

A missing cell on an established sparse axis can stand for zero. A missing axis key could mean a different dataset. That’s [why Ebo checks names](why-models.html#why-carry-axis-names) before it combines arrays.
