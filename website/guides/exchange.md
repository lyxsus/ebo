# Keep an answer up to date

A correction to a paper can change its explanation before it changes the answer. A list view and a proof panel need different notifications about that same edit.

## Start with a fixed view

```ebo
...std::rdf::prelude.
:: = <https://example.org/review/>.
lib = src::"./queries/library.ebo".
start = snapshot(load("./review.ttl"), infer: subclass, incremental: true).
before = watch(start, lib::works(::q), by: ?r).
one = remove(start, graph { b1 topic logic. }).
middle = advance(before, one).
two = remove(one, graph { b1 topic graphs. }).
after = advance(middle, two).
verifyWatch(after).
```

Look for `before`, `middle` and `after`. A **watch** remembers the query together with enough information to describe changes as it advances. The `by` argument groups results by reviewer. The Boolean at the end checks the maintained result.

| Stage | Visible pairs | Witnesses | What a reader should see |
| --- | --- | --- | --- |
| Before | 7 | 9 | Bo and b1 have two explanations. |
| Middle | 7 | 8 | The row stays. Its logic explanation disappears. |
| After | 6 | 7 | The graphs explanation goes too. Remove the row. |

## Check the update against a fresh query

Append `match(two, lib::works(::q)).` and compare it to `after`. A fresh calculation is a useful way to test an incremental one. The expected agreement includes more than the number of rows.

The [complete example](playground.html#queries/live.ebo) restores both topics, records all four states and checks each one. Try restoring just one. Which count goes back to its initial value?

## Decide what to send

A client displaying only names may need no update at the middle step. A client showing reasons does. If a mobile client might ask for a reason later, it needs a way to recover the evidence from that same version.

A related choice occurs when sending a calculation. You can send the result, or you can send a description with a parameter and let the receiver inspect it.

```ebo
fee(n: Int) = n * unit + 1.
message = encode(fee, unit: 3).
received = decode(message).
```

The receiver sees the captured price 3 and a parameter for the quantity. The number of tickets is still open. Change `unit` and watch the description change. Evaluating the function is a separate operation. [Why reading and running are separate](why-runtime.html).

## Go beyond the browser

Native [journals](#journal-and-recovery) retain revisions on disk. For exchange, the [wire vocabulary](#version-1-vocabulary) describes the supported expression records. To see the consequences of an update in an interface, [follow a user’s selection](interactive.html).
