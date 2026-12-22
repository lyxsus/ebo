# Check someone else’s answer

A colleague says Bo belongs on the list because of paper b1. You have the question and the same source files. How much of your colleague’s reasoning do you have to repeat?

## Check a small claim here

A proof gives a checker the steps to replay. In this example a local rule gives a library card to anyone who joins a branch.

```ebo
:: = <urn:library:>.
card = rule([[?person, joined, ?branch]],
            [?person, has, libraryCard]).
policy = theory([card]).
source = snapshot(graph { ada joined west. }).
goal = [ada, has, libraryCard].
proof = evidenceFor(derive(source, policy), goal).
ok = verifyEvidence(source, policy, goal, proof).
```

The checker finds the original membership, substitutes Ada and West into the rule, and confirms the final claim. Look for `ok = true`. Try changing the name in the goal to `bo`. The membership file says nothing about Bo. Missing support leaves an open question.

## Pass a certificate between processes

The native review example checks a different claim, this time about Bo. From a [built checkout](install.html), run the issuer and verifier as separate processes.

```sh
target/debug/ebo proof issue examples/review.ebo |
  target/debug/ebo proof verify examples/review.ebo -
```

The receipt reports two bindings and 18 steps. The graph and program are read again by the verifier. Its input tells it which assertions and rule steps to check. The verifier gets its rules from the request and inference profile.

## Read the promise precisely

One valid witness can establish that a row belongs. A proof listing one witness cannot tell you there are no others. This distinction matters when a [score counts all applicable paths](neural.html).

A source edit, even to a comment, changes the file identity. Check a new certificate against the new bytes. A matching digest alone tells you nothing about who produced it. The [file format](#wire-format) and [trust boundary](#authority) spell out the positive query fragment this checker accepts.
