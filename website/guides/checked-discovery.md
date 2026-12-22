# What can a program forget?

A form accepts at most one employer. If you only need a yes or no for today, keeping one bit sounds reasonable. Now let someone correct the form tomorrow.

## Start with a counterexample

Bo lists West and Lab. Cy lists West, Lab and East. Both fail. Remove West from each. Bo now passes and Cy still fails. A summary that treated those two answers as identical cannot handle that correction alone.

```ebo
:: = <urn:work:>.
places = [west, lab, east, north].
valid(s) = count(s) <= 1.
plan = discover(valid, places, edits: "mutable").
separate = distinguish(plan, [west, lab], [west, lab, east]).
after = runPlan(plan, [west, lab], [["remove", west]]).
```

Find the separating edit and `after = true`. A different valid separating edit may exist. Try replacing `west` in the last line with `north`. Removing a name that was never listed keeps Bo over the limit.

## Change the contract

<!--visual:memory-->

The same four names generate sixteen possible sets. A read-only decision needs two labels. Insertion needs six, since a repeated name and a new name have different effects. Arbitrary additions and removals require all sixteen. With known normalization, the linear summaries in this example need 1, 5 and 15 coordinates. [A coordinate count and a storage cost answer different questions](discovery.html).

## How much did Ebo discover?

You supplied a recognized observer, a finite universe and permitted edits. The search found distinctions that matter under that contract. A certificate can be checked. A counterexample rules out a particular shortcut. A residual leaves part of the work open.

The [read policy example](playground.html#compiler/contract.ebo) predicts every one of 256 cases correctly, yet 39 still need the original query for certification. This is why a good score alone cannot replace the [checked execution path](execution.html).

Try [the same question with aliases](playground.html#compiler/observations.ebo), or see [what goes wrong when an attention summary has to answer a new question](playground.html#neural/top-two.ebo).
