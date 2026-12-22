# Write a rule and check its evidence

A family tree records parent links. You want the reverse relationship as well, and you need to know which source link supports it.

## Derive one fact

```ebo
:: = <urn:family:>.
s = snapshot(graph { ada parent bo. }).
inverse = rule([[?x, parent, ?y]], [?y, child, ?x]).
policy = theory([inverse]).
facts = derive(s, policy).
goal = [bo, child, ada].
support = evidenceFor(facts, goal).
valid = verifyEvidence(s, policy, goal, support).
```

Look for **valid = true**. The outer list on the left contains the premises. The triple on the right is the conclusion. Every variable in the conclusion must come from the premises.

Read `rule` as a description. `theory` selects descriptions to use together. `derive` applies them to one snapshot. `verifyEvidence` receives the expected goal separately so the proof cannot decide what it was supposed to establish.

## Let the rule feed itself

```ebo
:: = <urn:routes:>.
s = snapshot(graph { a road b. b road c. d road d. }).
start = rule([[?x, road, ?y]], [?x, reaches, ?y]).
step = rule([[?x, reaches, ?y], [?y, road, ?z]],
            [?x, reaches, ?z]).
routes = derive(s, theory([start, step])).
destinations = pattern(?to) { a reaches ?to. }.
rows = match(snapshot(conclusions(routes)), destinations).
```

From a you reach **b and c**. The loop at d gives d a path to itself. Nothing gives a a path to d. Add `c road d.` and see what changes. Each round adds supported facts until another round adds nothing. This is a **least fixed point**.

## Ask about the proof itself

The [review rule program](playground.html#logic/rules.ebo) reflects a proof into an RDF graph and queries its immediate alternatives. A reflected proof is useful for inspection. Editing that graph doesn’t create evidence the checker will accept. You can [save it beside the facts](saving.html).

The current rule engine handles positive, finite rules over named IRI triples. It retains direct supports from the first round for each fact. Later cyclic explanations are outside that policy. Failure to find a proof leaves the goal unknown. See [the precise limits](#meaning) and [how to replay a proof independently](proofs.html).
