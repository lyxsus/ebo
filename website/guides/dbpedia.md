# Query DBpedia with Ebo

Which country does DBpedia list for Berlin today? [Open the live query in the Playground](playground.html#dbpedia/live.ebo).

## Ask DBpedia from the browser

1. Check the city under **Result**. Expand **Generated SPARQL** if you want to see the translation. Opening the program and choosing **Run** only prepare the request.
2. Choose **Query DBpedia** to send it once to [the public endpoint](https://dbpedia.org/sparql). DBpedia sees the query and your IP address. The browser omits credentials and the referring URL.
3. Compare the country IRI with **Raw SPARQL response**. Choose **Replay checkpoint** to recompute using the recorded reply without another request.
4. Choose **Walkthrough → Apply edit and run** for Paris, or replace `dbr::Berlin` with `dbr::Tokyo` and choose **Run**. Review the new query before sending it.

The [Ebo program](https://github.com/lyxsus/ebo/blob/main/examples/dbpedia/live.ebo) uses the same `pattern` and `match` as the saved graph below. The first argument to `match` is the endpoint IRI. The runtime compiles the pattern with the same translator as `ebo db sparql translate`, adds a five-row limit and pauses the session for approval. DBpedia evaluates the generated query. Ebo decodes the reply into distinct RDF rows.

The browser grants only one country edge for Berlin, Paris or Tokyo per approval. Other endpoints and predicates remain blocked. The runtime supports positive untyped patterns, projections, joins and unions with fully bound IRI outputs in this session path. The returned rows describe the bounded reply. They cannot establish completeness or recover DBpedia’s underlying proofs.

Each request asks for up to five distinct country IRIs. The browser refuses redirects and replies over 32 KiB and stops waiting after 30 seconds. An empty response table means no bindings were returned. An endpoint error, browser restriction or timeout leaves the question unanswered. Retry later or try the offline example below. A live answer can change or be incomplete.

<a id="follow-the-link-in-your-browser"></a>

## Offline example with two saved triples

Use the saved facts to see how an RDF join works even without a network connection. Choose **Run**. This example uses a [two-triple fixture](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/berlin.nq) from DBpedia. This example never contacts DBpedia.

```ebo checked none result
dbr:: = <http://dbpedia.org/resource/>.
dbo:: = <http://dbpedia.org/ontology/>.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.

places = graph {
    dbr::Berlin dbo::country dbr::Germany.
    dbr::Germany rdfs::label "Germany"@en.
}.
lookup = pattern(?country, ?name) {
    dbr::Berlin dbo::country ?country.
    ?country rdfs::label ?name.
}.
result = match(snapshot(places), lookup).
```

The first fact takes you from [Berlin](http://dbpedia.org/resource/Berlin) to the IRI for [Germany](http://dbpedia.org/resource/Germany). The second supplies the English label. Both clauses must agree on `?country`. Change just the label to `"Deutschland"@de` and run again. The name changes while the IRI stays the same.

## Query the saved graph offline

From a [local checkout](install.html#build-the-command-line-tool), run the following in a Unix shell. Keep the same terminal for the next steps. The fixture and [query files](https://github.com/lyxsus/ebo/tree/main/integration/dbpedia) come with the repository.

```sh
cargo build --locked -p ebo-cli
ebo=./target/debug/ebo
q=integration/dbpedia
tmp=$(mktemp -d)
"$ebo" db sparql import "$tmp/saved.db" 0 "$q/berlin.nq"
"$ebo" db sparql query "$tmp/saved.db" 1 "$q/local.rq"
```

Importing into a fresh database at base `0` creates revision `1`. [local.rq](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/local.rq) joins the two statements and filters for an English label. Look in the JSON under `results.bindings` for one row.

| Variable | RDF value |
| --- | --- |
| city | `http://dbpedia.org/resource/Berlin` |
| country | `http://dbpedia.org/resource/Germany` |
| name | `"Germany"@en` |

To return only the city and country, use the [Ebo pattern](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/country.ebo). Inspect the generated SPARQL before running it on the same revision.

```sh
"$ebo" db sparql translate "$q/country.ebo"
"$ebo" db sparql query "$tmp/saved.db" 1 "$q/country.ebo"
```

The pattern translates to `SELECT DISTINCT`. If source rows repeat, ordinary SPARQL `SELECT` can return duplicates. The Ebo pattern returns distinct pairs.

## Ask DBpedia directly

[DBpedia’s public endpoint](https://www.dbpedia.org/resources/sparql/) is shared. The live examples pin a subject or a country and request at most five bindings per remote query. Run them individually. A timeout can produce partial data, and results may change. You can always return to the saved graph.

[The first query](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/country.rq) asks for Berlin’s country without fetching its label.

```sparql
PREFIX dbo: <http://dbpedia.org/ontology/>
PREFIX dbr: <http://dbpedia.org/resource/>

SELECT ?country WHERE {
  dbr:Berlin dbo:country ?country .
}
LIMIT 5
```

```sh
endpoint=https://dbpedia.org/sparql
"$ebo" db sparql client "$endpoint" "$q/country.rq"
```

Look for `http://dbpedia.org/resource/Germany`. Keep the `http:` spelling of these RDF identifiers even though the endpoint uses HTTPS. Changing the scheme changes the term.

## Save a live graph

[berlin.rq](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/berlin.rq) asks DBpedia for the country and its English label inside a `SERVICE` clause. Ebo builds the two connected statements locally with `CONSTRUCT`. This keeps graph serialization under Ebo’s control when a remote server prefers JSON.

```sh
"$ebo" db commit "$tmp/query.db" 0 examples/quickstart/server-data.ebo
"$ebo" db sparql query "$tmp/query.db" 1 "$q/berlin.rq" "$endpoint" > "$tmp/berlin.nt" &&
  test -s "$tmp/berlin.nt" &&
  "$ebo" db sparql import "$tmp/live.db" 0 "$tmp/berlin.nt" &&
  "$ebo" db sparql query "$tmp/live.db" 1 "$q/local.rq"
```

The empty database gives the local query a starting revision. The final URL argument on the query grants access to the exact remote endpoint for this invocation. The last command runs offline against the new revision. A failed or empty fetch skips the import and leaves `saved.db` untouched. Use a new scratch directory for another run.

## Join local facts with a live capital

[The federated query](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/federated.rq) reads the city and country from `saved.db`. Its remote subquery asks only for Germany’s capital. The shared `?country` joins the rows by IRI.

```sh
"$ebo" db sparql query "$tmp/saved.db" 1 "$q/federated.rq" "$endpoint"
```

A matching row has Berlin as both `city` and `capital`, with Germany between them. The local revision stays fixed. The remote answer can change and is never written back by this query.

Try omitting the URL. Ebo reports that the service is unsupported because this invocation lacks a grant. A `SERVICE` clause alone cannot authorize network access. Review the remote pattern before granting access because it can send query terms to the endpoint.

The [fixture attribution](https://github.com/lyxsus/ebo/blob/main/integration/dbpedia/README.md#fixture-attribution) credits DBpedia and Wikipedia contributors under [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/).

For another local example, [query a pinned library snapshot](execution.html#query-a-pinned-rdf-snapshot).
