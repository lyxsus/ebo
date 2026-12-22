# Experiments you can edit

Pick a question. Predict the result before you press **Run**. Then change one input and see whether the effect matches your prediction. **Reset** restores the original program. **Playground** carries your changes to a larger editor in this tab.

## Who works together?

Ada and Bo share a lab. Change Cy’s employer to the same lab and see how many rows the join adds. The relation includes each person paired with themselves.

```ebo
:: = <urn:teams:>.
g = graph {
    ada employer lab.
    bo employer lab.
    cy employer west.
}.
peers = pattern(?a, ?b) {
    ?a employer ?team.
    ?b employer ?team.
}.
pairs = match(snapshot(g), peers).
```

**Check your count.** Ada and Bo give four ordered pairs together. Cy adds a fifth. Move Cy to the lab and the result grows to nine. [See how the join works](patterns.html).

## An explanation with two paths

Change one topic and inspect the witnesses that still support the row.

```ebo
:: = <urn:study:>.
g = graph {
    ada { topic maps, rivers }.
    bo { topic maps, rivers }.
}.
related = pattern(?p) {
    ada topic ?t.
    ?p topic ?t.
}.
answers = match(snapshot(g), related).
why(answers, p: bo).
```

Look for Bo’s two witnesses, maps and rivers. Remove rivers from Bo alone. Ada and Bo still share maps, so Bo remains in the list with one witness. [Try the same edit in a review](review.html).

## Solve a small packing problem

Find all ways to fill exactly 24 slots using packs of four and six. Try 25.

```ebo
space = (?a in 0..6) & (?b in 0..4) & (4 * ?a + 6 * ?b == 24).
packs = solve(space).
```

For 24, the pairs of pack counts are (0, 4), (3, 2) and (6, 0). Both pack sizes are even, so an odd total is impossible. Compare this with [running out of search time](solving.html).

## Work with missing information

A base price arrives before the number of tickets. Inspect the residual expression before filling the second input.

```ebo
charge = ?tickets * ?price + 2.
quoted = reduce(charge, price: 7).
total = reduce(quoted, tickets: 3).
why(total).
```

The quote still contains `?tickets`. Three tickets bring the total to 23. Set the count to zero and check which charge remains.

## Match features by name

The two rows use opposite column orders. Compare a positional dot product with a keyed one.

```ebo
weights = keyed(["art", "math"], [2, 7]).
features = keyed(["math", "art"], [1, 5]).
naive = dot(values(weights), values(features)).
aligned = dot(weights, align(features, keys(weights))).
```

The first calculation gives 37. Aligning the labels gives 2 × 5 + 7 × 1 = 17. Can you reorder the input without changing the second score? [Follow a matrix by key](planning.html).

## Derive a consequence

Change the source edge and see whether the reverse edge still has a proof.

```ebo
:: = <urn:family:>.
source = snapshot(graph { ada parent bo. }).
inverse = rule([[?x, parent, ?y]], [?y, child, ?x]).
policy = theory([inverse]).
facts = derive(source, policy).
goal = [bo, child, ada].
support = evidenceFor(facts, goal).
valid = verifyEvidence(source, policy, goal, support).
```

The first check gives `true`. A new fact about someone else cannot prove the same claim about Bo. [Read how proof checking works](proofs.html).

## A reusable type

Replace the string with a Boolean and compare normal evaluation with checked evaluation.

```ebo
optionalText(t: Type): Type = t | String.
Label = optionalText(Int).
code: Label = 17.
fallback: Label = "pending".
```

`Label` accepts either an integer or a string. Replace `"pending"` with `false` and open **Playground** to compare the two modes. Changing mode requires a fresh run.

## Change a graph without losing the original

Try removing the second employer instead. Each match reads its own snapshot.

```ebo
:: = <urn:edits:>.
start = snapshot(graph { bo { employer west, east }. }).
jobs = pattern(?place) { bo employer ?place. }.
next = remove(start, graph { bo employer west. }).
before = match(start, jobs).
after = match(next, jobs).
```

The old view returns both places. The new view only returns East. [Track the answers across several edits](exchange.html) or [pick another problem](examples.html).
