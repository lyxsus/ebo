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

## Check a larger program

The same two commands work on programs with rules, inference, `atLeast` and exclusions. This one asks why Lee can take a repair job. Lee must have both skills and must not be busy.

```sh
target/debug/ebo proof issue examples/programs/dispatch.ebo |
  target/debug/ebo proof verify examples/programs/dispatch.ebo -
```

The receipt shows the two skills that were counted and `"absences":1` for the check that Lee is not busy. The checker looks through the source facts for that part, because a missing fact has no proof steps of its own.

A program with several `why` answers needs a name at the end of both commands. For a claim about a derived fact, name an `evidenceFor` result. A `why` over a path gets one proof or more for each place the path reaches, as in `examples/programs/outage.ebo`. [The full list](#current-programs) names every supported operation.

## Read the promise precisely

One valid witness can establish that a row belongs. A proof listing one witness cannot tell you there are no others. This distinction matters when a [score counts all applicable paths](neural.html).

For the review example, a source edit changes the file identity, even in a comment. For larger programs, only a change of the rules, facts or question counts. Either way, check a new certificate against the new source. A matching digest alone tells you nothing about who produced it. The [file format](#wire-format) and [trust boundary](#authority) spell out what this checker accepts.
