# Decide a delivery route with live RDF

Can we route a shipment to Berlin through an active warehouse? The destination's country comes from DBpedia. Warehouse assignments and availability are our own local business facts. Ebo joins them by RDF identity, applies a rule and verifies the evidence for a route.

[Open the live delivery scenario in the Playground](playground.html#dbpedia/live.ebo).

## Run the scenario

1. Open the example. **Generated SPARQL** shows the query that Ebo compiled from its pattern. No network request is sent yet.
2. Choose **Query DBpedia**. This sends one approved read-only query to [the public endpoint](https://dbpedia.org/sparql). DBpedia sees the query and your IP address; the browser sends no credentials or referring URL.
3. Inspect the country observed, local warehouse facts, proposed route and proof check. Berlin is expected to lead to Germany and an active Berlin warehouse.
4. Choose **Replay checkpoint**. The recorded response is evaluated again without contacting DBpedia.

## External facts, local policy

The [whole Ebo program](https://github.com/lyxsus/ebo/blob/main/examples/dbpedia/live.ebo) keeps the data sources distinct. Its first stage asks an external question using ordinary Ebo matching:

```text
dbpedia = <https://dbpedia.org/sparql>.
lookup = pattern(?country) {
    dbr::Berlin dbo::country ?country.
}.
observed = match(dbpedia, lookup).
```

The runtime compiles the pattern to SPARQL and resumes the session with typed RDF rows. The second stage describes the company's fictional warehouses, including an inactive warehouse in France:

```text
...std::rdf::prelude.
dbr:: = <http://dbpedia.org/resource/>.
:: = <urn:delivery:>.
local = snapshot(graph {
    dbr::Germany warehouse berlinHub.
    dbr::France warehouse parisHub.
    dbr::Japan warehouse tokyoHub.
    berlinHub status Active.
    parisHub status Maintenance.
    tokyoHub status Active.
}).
```

This is local policy data, not a claim about real warehouses. Ebo derives routes from these facts using a declared rule:

```text
policy = theory([rule(pattern(?country, ?hub) {
    ?country warehouse ?hub.
    ?hub status Active.
}, [?country, dispatchVia, ?hub])]).
run = derive(local, policy).
eligible = snapshot(conclusions(run)).
routes(c) = pattern(?hub) { $c dispatchVia ?hub. }.
```

The observed country becomes the parameter `c`; matching against the derived local graph joins by the exact country IRI. For each resulting route, Ebo obtains the rule evidence with `evidenceFor` and checks it using `verifyEvidence`. The program returns the local premises as well as the checked route.

## Change the destination or policy

In the Playground use **Walkthrough → Apply edit and run** to change Berlin to Paris. Approve the new query.

| Destination | Expected country | Local warehouse | Decision |
| --- | --- | --- | --- |
| Berlin | Germany | Active | Dispatch available |
| Paris | France | Maintenance | Manual review |
| Tokyo | Japan | Active | Dispatch available |

These are expected results based on the current remote reply, not hard-coded remote facts. Change `parisHub status Maintenance` to `parisHub status Active` in the Ebo source and run the Paris request again. The observed country stays the same but the local rule and verified conclusion now allow dispatch. This change needs a new checkpoint because the program changed.

No or multiple distinct observed countries result in manual review; a country with no matching verified local route also results in manual review. A network error leaves the session waiting, rather than manufacturing an answer.

## Reproduce the local decision without a network

This small offline control uses the saved Berlin → Germany fact instead of making a request. It joins that fixture with the same fictional warehouse policy. It is not a live DBpedia result.

```ebo checked none result
...std::rdf::prelude.
...std::logic::prelude.
dbr:: = <http://dbpedia.org/resource/>.
dbo:: = <http://dbpedia.org/ontology/>.
:: = <urn:delivery:>.
source = snapshot(graph {
    dbr::Berlin dbo::country dbr::Germany.
    dbr::Germany warehouse berlinHub.
    berlinHub status Active.
}).
policy = theory([rule(pattern(?country, ?hub) {
    ?country warehouse ?hub.
    ?hub status Active.
}, [?country, ::dispatchVia, ?hub])]).
run = derive(source, policy).
routes = pattern(?country, ?hub) {
    dbr::Berlin dbo::country ?country.
    ?country dispatchVia ?hub.
}.
result = match(snapshot(conclusions(run) | asserted(source)), routes).
```

Change `berlinHub status Active` to `berlinHub status Maintenance`. The derived match disappears. This control isolates the local rule from network availability. The saved city fact is from [DBpedia and Wikipedia contributors](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/README.md#fixture-attribution).

## What the proof means

A verified route establishes that the local rule follows from the local snapshot. The checkpoint preserves the exact external query and response used for the country join. It does **not** prove that DBpedia's answer is complete, current or true, and cannot recover its underlying derivation. Nothing here actually books or dispatches a shipment.

This example's browser grant is deliberately narrow: one country edge for Berlin, Paris or Tokyo, at most five distinct IRIs, 32 KiB response, 30-second timeout, no redirects. Other endpoints and predicates are blocked. The browser's job is transport and presentation; the decision and proof check run in Ebo.

For direct SPARQL, local import and federated query commands, see the [integration fixtures and CLI notes](https://github.com/lyxsus/ebo/tree/main/integration/dbpedia) and [command-line reference](cli.html).
