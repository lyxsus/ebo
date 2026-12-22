# Ask an equation for its inputs

A venue has tables for four and six. You know the number of guests. Can you fill every seat exactly? Start with what’s unknown and say which combinations are possible.

## Try a finite problem

<!--visual:solve-->

```ebo
room = (?x in 0..7) & (?y in 0..5).
full = 4 * ?x + 6 * ?y == 24.
tables = solve(room & full).
```

There are **three solutions**. Use four six-seat tables, three fours and two sixes, or six fours. Both endpoints of `0..7` are included. The whole search has 8 × 6 possibilities.

## Ask the same relation backwards

```ebo
Square = pattern(?x: Int, ?y: Int) {
    ?y == ?x * ?x.
}.
forward = solve(Square & (?x == 3)).
backward = solve(Square & (?y == 9)).
positive = solve(Square & (?y == 9) & (?x > 0)).
```

Fixing `x` gives one answer. Fixing `y` gives **−3 and 3** as possible inputs. The final condition keeps just 3. Picking a single inverse automatically would have lost a valid solution.

## Keep the part you don’t know

```ebo
charge = ?tickets * ?price + 2.
quote = reduce(charge, price: 7).
total = reduce(quote, tickets: 3).
why(total).
```

`quote` is a **residual**. It still needs the number of tickets. Give it three and the result is **23**. `reduce` supplies known values and simplifies. `solve` searches for values that satisfy a relation.

## Tell “no” from “not finished”

```ebo
goal = (?x in 1..3) & (?y in 1..3) & (?x * ?y == 6).
early = solve(goal, budget: 8).
again = solve(early, budget: 9).
```

The first request has too little budget to certify every answer. The second can inspect all nine pairs and finds **(2, 3)** and **(3, 2)**. Retrying reuses the question and applies a fresh budget.

| Report | What you may conclude |
| --- | --- |
| Empty | No binding satisfies the stated conditions in this domain |
| Unique or finite | There is a complete answer or list of answers |
| Family | A formula describes multiple answers |
| Residual or exhausted | An obligation remains open |

Try changing [the number system](playground.html#math/domains.ebo), solving [a matrix for its weights](playground.html#math/matrix.ebo) or testing [where cancellation fails](playground.html#compiler/guarded.ebo). [Why the domain and budget are explicit](why-evidence.html#why-can-a-solver-stop-with-a-question).
