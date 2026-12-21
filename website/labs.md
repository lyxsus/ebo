# Experiments you can edit

Each program runs locally in a fresh WebAssembly instance. Change one input, run it again and compare the result.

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

## Solve a small packing problem

Find all ways to fill exactly 24 slots using packs of four and six. Try 25.

```ebo
space = (?a in 0..6) & (?b in 0..4) & (4 * ?a + 6 * ?b == 24).
packs = solve(space).
```

## Work with missing information

A base price arrives before the number of tickets. Inspect the residual expression before filling the second input.

```ebo
charge = ?tickets * ?price + 2.
quoted = reduce(charge, price: 7).
total = reduce(quoted, tickets: 3).
why(total).
```

## Match features by name

The two rows use opposite column orders. Compare a positional dot product with a keyed one.

```ebo
weights = keyed(["art", "math"], [2, 7]).
features = keyed(["math", "art"], [1, 5]).
naive = dot(values(weights), values(features)).
aligned = dot(weights, align(features, keys(weights))).
```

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

## A reusable type

Replace the string with a Boolean and compare normal evaluation with checked evaluation.

```ebo
optionalText(t: Type): Type = t | String.
Label = optionalText(Int).
code: Label = 17.
fallback: Label = "pending".
```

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
