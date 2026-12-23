# Follow Berlin’s country link in DBpedia

Which country does DBpedia associate with Berlin, and is Berlin also its capital? Start with two pinned triples. Then try a live lookup, save a fresh graph and join a local fact with a live one. The [website walkthrough](https://lyxsus.github.io/ebo/dbpedia.html) uses the same external country query in a delivery-policy example.

For a live browser lookup, [open the Ebo program](https://lyxsus.github.io/ebo/playground.html#dbpedia/live.ebo) and choose **Query DBpedia**. The [source](../../examples/dbpedia/live.ebo) matches an ordinary RDF pattern against an endpoint IRI. Ebo compiles the query and decodes the approved reply, joins its country IRI to a fictional local warehouse policy, derives a proposed route, and checks its local proof. Try Paris by editing the city: its fictional warehouse is under maintenance, so the result requires manual review. Replaying a checkpoint uses the saved reply. The [offline lesson](https://lyxsus.github.io/ebo/playground.html#lesson/dbpedia/1) uses one saved country fact and fictional warehouse facts to isolate the local rule.

Run the examples from the repository root in the same shell. Once the CLI is built, the first section works offline.

## Read a fixed snapshot

```sh
cargo build --locked -p ebo-cli --bin ebo
ebo=./target/debug/ebo
tmp=$(mktemp -d)
db="$tmp/pinned.db"
"$ebo" db sparql import "$db" 0 integration/dbpedia/berlin.nq
"$ebo" db sparql query "$db" 1 integration/dbpedia/country.ebo
"$ebo" db sparql query "$db" 1 integration/dbpedia/local.rq
```

Importing [berlin.nq](berlin.nq) creates revision 1 with two triples. The [Ebo pattern](country.ebo) returns the city and country IRIs. [The local SPARQL query](local.rq) follows the country IRI to its English label. Expect one row with [Berlin](http://dbpedia.org/resource/Berlin), [Germany](http://dbpedia.org/resource/Germany) and the language-tagged string `"Germany"@en`. The IRI is the join key. The label is display text.

## Ask the public endpoint

```sh
endpoint=https://dbpedia.org/sparql
"$ebo" db sparql client "$endpoint" integration/dbpedia/country.rq
```

[The SELECT query](country.rq) starts at Berlin and requests at most five country bindings. A typical result has the IRI `http://dbpedia.org/resource/Germany`. Preserve the resource IRIs exactly even though the service uses HTTPS.

## Save a linked graph

[berlin.rq](berlin.rq) asks the service for at most five country and label pairs. Ebo runs the outer CONSTRUCT locally and writes N-Triples. The empty starter dataset gives the query a local revision. Use a separate destination because import replaces a snapshot.

```sh
"$ebo" db commit "$tmp/empty.db" 0 examples/quickstart/server-data.ebo &&
"$ebo" db sparql query "$tmp/empty.db" 1 integration/dbpedia/berlin.rq "$endpoint" > "$tmp/berlin.nt" &&
test -s "$tmp/berlin.nt" &&
"$ebo" db sparql import "$tmp/live.db" 0 "$tmp/berlin.nt" &&
"$ebo" db sparql query "$tmp/live.db" 1 integration/dbpedia/local.rq
```

The command chain stops on a failed or empty fetch. The pinned database stays available. Repeat the last command without network access to inspect just the data you imported.

## Join local and remote data

```sh
"$ebo" db sparql query "$db" 1 integration/dbpedia/federated.rq "$endpoint"
```

[The federated query](federated.rq) reads the city and country from the pinned revision. Its SERVICE subquery requests Germany’s capital and joins on the country IRI. A typical row is Berlin, Germany, Berlin. Only the first two columns come from the local graph. Omitting the final URL intentionally fails because Ebo needs an exact SERVICE grant. Review the remote pattern before granting access. It sends query terms to DBpedia.

The [public endpoint](https://www.dbpedia.org/resources/sparql/) is shared and subject to fair use. Keep the anchors and limits. Responses may change, be partial or time out. If a live request fails, run the offline section to test local execution independently.

## Fixture attribution

The two triples in [berlin.nq](berlin.nq) are a small selection from [DBpedia](https://www.dbpedia.org/about/), derived from Wikipedia contributors’ work on [Berlin](https://en.wikipedia.org/wiki/Berlin) and [Germany](https://en.wikipedia.org/wiki/Germany). This fixture uses the [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) option described in [DBpedia’s attribution guidance](https://mappings.dbpedia.org/index.php/DBpedia_Mappings%3ACopyrights). The terms are preserved and serialized as default-graph N-Quads.
