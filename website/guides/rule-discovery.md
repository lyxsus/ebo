# Learn a shortcut without adding an axiom

In every example you’ve seen, an alias points to the right class. Should you infer class membership from an alias? A training set can suggest that rule. To reuse it safely on new data, you need a reason it follows from the policy.

## Compare two guesses

```ebo
:: = <urn:school:>.
first = rule([[?x, enrolled, ?c]], [?x, attends, ?c]).
second = rule([[?x, attends, ?c]], [?x, member, ?c]).
policy = theory([first, second]).
short = rule([[?x, enrolled, ?c]], [?x, member, ?c]).
guess = rule([[?x, alias, ?c]], [?x, member, ?c]).
good = proveRule(policy, short).
checked = verifyRule(policy, short, good).
bad = proveRule(policy, guess).
limited = proveRule(policy, guess, budget: 0).
```

The enrollment rule can be replayed by putting two steps together. The alias rule has a counterexample. A world containing an alias alone satisfies the policy without giving the person a membership. The last attempt runs out of budget. An unfinished search cannot tell us whether the guess works.

**Try a change.** Add `rule([[?x, alias, ?c]], [?x, enrolled, ?c])` to the policy. The second guess now has a proof, because you supplied a new premise connecting the two meanings.

## Let examples propose the rule

In the [discovery walkthrough](playground.html#logic/discovery.ebo), every training edge has a misleading twin. Four templates describe the possible shapes of paths. Ebo withholds the answer labels, then fills in predicate names that explain those answers.

Of 30 proposed rules, four have proofs. One already exists, leaving three shortcuts. A fresh graph sends the misleading paths to `Bogus`. Compare `slow` and `fast`. The original rules can still handle a longer path than any proposed shortcut.

## What the compiler earned

`extend` creates a plan. Each shortcut expands back to the original policy when the checker asks for evidence. A useful acceleration must still account for [which observations matter](foundations.html), including whether a client needs every proof. A complete search here only covers the supplied templates and limits.
