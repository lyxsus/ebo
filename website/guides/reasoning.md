# Ask which facts follow

A directory says Bo is a Fellow. A query asks for researchers. Should Bo appear? First decide which rules the query may use, then decide whether Researcher is a condition or a promise.

## Compare two views of one graph

```ebo
:: = <urn:staff:>.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
g = graph {
    bo: Fellow.
    Fellow rdfs::subClassOf Researcher.
}.
team = pattern(?who) { ?who: Researcher. }.
direct = match(snapshot(g), team).
inferred = match(snapshot(g, infer: subclass), team).
why(inferred, who: bo).
```

The direct view has **zero rows**. The subclass view has **one**. The explanation identifies two assertions and the step connecting them. The graph itself still has two triples.

## Choose how far to infer

Suppose the directory records that the lab employs Bo. Our query needs Bo’s employer. We have also declared the two properties to be inverses, the domain of employer to be Fellow, and Fellow a subclass of Researcher.

<!--visual:infer-->

| View | Use it when you need… |
| --- | --- |
| Default | Facts as recorded |
| `subclass` | Membership through class inheritance |
| `rdfsClosure` | Supported RDFS rules including property hierarchy, domain and range |
| `owlRL` | Supported OWL rules such as inverse properties and equality |

These names describe [specific rule sets](#inference-support-table). A successful run doesn’t imply coverage of every RDF or OWL entailment.

## Filter candidates or check a promise

```ebo
:: = <urn:staff:>.
s = snapshot(graph {
    q { optedIn bo, cy }.
    bo: Researcher.
}).
selected = pattern(?r) { q optedIn ?r. ?r: Researcher. }.
promised = pattern(?r: Researcher) { q optedIn ?r. }.
filtered = match(s, selected).
audited = checkTypes(s, promised).
```

The first body admits **only Bo**. The second admits **Bo and Cy**, then asks for type evidence about each. You should see an **unknown** note for Cy. An absent class assertion leaves the promise unproven.

> **Repair the input.** Add `cy: Researcher.` inside the graph. Run again. Both people now pass and the unknown note disappears. [Why annotations don’t silently discard rows](why-evidence.html#why-is-an-annotation-a-promise).

## Describe a record

```ebo
:: = <urn:staff:>.
s = snapshot(graph {
    bo: Researcher { employer lab }.
    lab: Company.
}).
Staff = Researcher & { employer: Company+; email: String? }.
chosen: at(s, Staff) = bo.
```

Read `+` as one or more, `?` as zero or one, `*` as any number and no suffix as exactly one. Each employer must meet the Company check. `at` names the graph view for the promise. Other properties are allowed.

Use **Type check** in the playground for static checks. It can defer graph-dependent obligations. Use **Run** to inspect evidence and **Run checked** to withhold results when an evaluated obligation fails. A [SHACL report](validation.html) is useful when the failures themselves are the data you need.
