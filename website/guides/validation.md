# Turn a policy into a report

A directory import can store one employer per person. A record lists two. You want a report that identifies the record, the field and the rule, so the owner can decide what to do.

## Change one side at a time

<!--visual:shape-->

The same record can pass one client’s policy and fail another’s. That’s a reason to keep a shape separate from the data it checks.

## Validate a single person

SHACL is a language for describing constraints on RDF graphs. The **target** chooses who to inspect. The **path** picks the values. A constraint such as `sh::maxCount` checks those values.

```ebo
:: = <urn:staff:>.
sh:: = <http://www.w3.org/ns/shacl#>.
g = graph { bo { employer lab, west }. }.
policy = graph {
    oneJob: sh::NodeShape {
        sh::targetNode bo;
        sh::property { sh::path employer; sh::maxCount 1 }
    }.
}.
report = validate(g, policy).
```

Expect **one violation** for Bo’s employer. Change `west` to `lab`. The graph now holds one distinct employer, so the count passes. Two occurrences can describe one fact.

## Query the violations

The bundled directory stores its policy in a named graph. Select it explicitly. The output of `reportGraph` can be matched like any other RDF graph.

```ebo
:: = <https://example.org/review/>.
sh:: = <http://www.w3.org/ns/shacl#>.
directory = load("./data.ebo").
policy = snapshot(directory, named: shapes).
report = validate(snapshot(directory), policy).
issues = pattern(?who, ?field) {
    ?issue { sh::focusNode ?who; sh::resultPath ?field }.
}.
rows = match(snapshot(reportGraph(report)), issues).
```

Look for **bo** and **employer**. Use `conforms` when you just need a Boolean. A nonconforming `validate` report is inspectable in ordinary mode. Checked execution rejects it.

## Check the targets before celebrating

A report with zero violations may also have zero targets. Try [adding targets by inference](playground.html#reasoning/targets.ebo) or [removing one class assertion](playground.html#reasoning/scoped.ebo). Look at the target count each time.

For more complex rules, [require at least one company and exactly one contact method](playground.html#reasoning/qualified.ebo). A qualified minimum tests how many values meet a condition. An ordinary field type tests every value.

Read [why OWL and SHACL can disagree](why-evidence.html#why-can-owl-and-shacl-disagree) and the [supported SHACL components](reasoning.html#validation-support-table) before relying on a policy from another tool.
