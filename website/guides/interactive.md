# What happens to a selection?

A reviewer moves from second place to first while someone is reading a profile. If the interface remembers “row two”, it might put the focus on another person. Give the selection a key that survives a reorder.

## Follow the person

[Open the two card descriptions](playground.html#ui/cards.ebo). The key is the ordered pair `[q, bo]`. It identifies Bo in the context of request q. The rank, score, source evidence and view revision can all change independently.

The user should be able to keep reading Bo’s explanation after a move. If the evidence changes, refresh the explanation. If Bo leaves the result, remove the eligibility claim. Avoid silently switching to the person now in the same position.

## Recheck a choice after an edit

```ebo
...std::rdf::prelude.
...std::ui::prelude.
:: = <https://example.org/review/>.
lib = src::"./queries/library.ebo".
s = snapshot(load("./review.ttl"), infer: subclass).
rule = atLeast(lib::works(::q), 2, by: ?r, distinct: ?w).
choice = selectCard(cards(s, rule, ::q), [::q, ::bo]).
later = remove(s, graph { b2 topic logic. }).
decision = recheck(choice, later).
```

Look for `accepted` in `decision`. It is **false**. Bo now has only one relevant paper. The two topics on b1 cannot turn it into two works. This example isolates the count. The [full policy](live.html) checks conflicts too.

> **Try the original view.** Replace `later` with `s` in the last line. The decision becomes true. The original check was valid for its view. Reusing it after an edit would have been a mistake.

## Separate a request from an effect

A click can create an **intent**, a description of a desired action. It contains a logical identity, key and base revision. Dispatch makes a delivery attempt. A host decides whether the intent is still authorized and eligible before it commits and records a receipt.

| Event | What you can conclude |
| --- | --- |
| Preview | The proposed change is available for inspection. |
| Cancel before dispatch | This attempt will not be sent. |
| Cancel while in flight | The receiver may still commit. Check the outcome. |
| Retry the same intent | A completed intent can return its earlier receipt. |
| Submit two equal requests deliberately | Their distinct identities let the host treat them separately. |

The browser example performs a local recheck. The [native trace](#replay-a-local-action) exercises a scripted host. These scopes keep the example reproducible without suggesting that a remote system has performed a real assignment.

## Next, add a model

The [assignment example](playground.html#ui/assignment.ebo) shows the policy with no model. Now [watch the same keys move](live.html) under ranking. See [why a click needs an identity](why-runtime.html#why-does-a-click-need-an-identity) for the tradeoff behind the two identities.
