# Two averages walk into a merge

One computer returns an average of 2. Another returns 8. Is the combined average 5? Only if both sides carry the same weight. An attention layer faces this problem every time a single query spans two pieces of a sequence.

## Break the obvious shortcut

<!--visual:pool-->

Give the first pool three units of weight and the second one. The first contributes 6 to the weighted sum and the second 8. Divide 14 by the total weight, 4. The answer is **3.5**.

The next calculation gives the compiler a formula for a whole pool. It asks for a way to run that formula in pieces.

```ebo
:: = <urn:pool:>.
average(scores, values) = dot(map(exp, scores), values) / sum(map(exp, scores)).
plan = compilePool(average).
chunks = [[[a, 1, 2], [b, 2, 2]], [[c, 1, 8]]].
run = executeWeights(plan, chunks).
result = answer(run).
checked = verifyWeights(plan, chunks, run).
```

Each inner record holds a token name, its positive weight after exponentiation, and its value. The answer is the exact fraction `7/2`. The checker compares the proposed calculation with the input and the plan.

**Try a change.** Replace `[c, 1, 8]` with `[c, 3, 8]`. The two pools now carry equal weight. The result becomes 5. [Compare a search with no room to explore](playground.html#neural/merge.ebo).

## Learn which number is missing

Imagine two pools that both return 2. Add the same token of value 8 to each. A small pool moves further towards 8. A large pool barely moves. That single probe can expose a distinction their current answers conceal.

One working representation stores the total weight and the weighted sum. Add the two totals independently, then divide once at the end. Another stores the mean and total weight and uses a weighted merge. The choice of representation changes the work required to combine results.

## Know when to stop

The runtime recognizes a limited family of formulas. Its checked plan assumes compatible queries, disjoint tokens and the declared arithmetic. Change the contract to [keep the two best tokens](playground.html#neural/top-two.ebo) and two totals no longer tell you enough. The studies below explore how to find both the representation and the operation that combines it.
