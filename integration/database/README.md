# An RDF database written in Ebo

`ebo-db` is a SPARQL server whose store and query engine are the Ebo files in
this directory. Use it to see what Ebo can do as a database on your own data.
It is separate from `ebo db sparql`, which hands queries to Oxigraph.

## Run it

```sh
cargo build --release -p ebo-cli --bin ebo-db
target/release/ebo-db import data.db dataset.ttl more.nq.gz
target/release/ebo-db serve data.db
curl --data-urlencode 'query=SELECT * { ?s ?p ?o } LIMIT 10' http://127.0.0.1:7878/sparql
```

- `import` reads `.nt`, `.nq`, `.ttl`, `.trig`, `.rdf`, `.owl` and `.jsonld`, each
  optionally with `.gz`. It adds to the database unless you pass `--replace`.
  `--graph IRI` puts the triples of a file without graphs into that graph.
- `query data.db q.rq` runs one query and prints the time it took.
- `serve` listens on `127.0.0.1` only. It takes `--port`, `--workers`,
  `--union-default-graph` and `--writable`, which allows SPARQL updates. An
  update rebuilds the whole store.
- `--program integration/database` runs the Ebo files from disk, so you can
  change the engine without rebuilding.

`GET /` reports the size of the store. `POST` and `GET /sparql` follow the
SPARQL protocol, with JSON, XML, CSV and TSV results.

## What is Ebo and what is not

Ebo does the database work: `store.ebo` sorts the quads into indexes,
`match.ebo` joins patterns and follows paths, `sparql.ebo` runs the operators,
`expression.ebo` and `terms.ebo` evaluate filters and functions, `group.ebo`
sorts and aggregates.

The Rust host in `crates/ebo-cli/src/bin/ebo-db` parses RDF and SPARQL, numbers
the terms, speaks HTTP, writes results and saves the store to disk. The columns
of numbers are handled by `std::columns`, which was added for this database.

## Differences from other servers

- Literals are kept as written. `"007"` and `"7"` are two terms, where
  Oxigraph stores one.
- Not supported: `SERVICE`, `LOAD`, RDF-star triple terms, `RAND`, `UUID`,
  `BNODE`, `MD5`, `SHA1`, `SHA384`, `SHA512`, custom aggregates, and functions
  beyond the XSD casts.
- `EXISTS` works in a filter, alone or with `&&`, `||` and `!`.
- Empty named graphs are not kept.
- There is no query time limit.

## Speed

Joins, scans and counting work on whole columns. A filter or function that has
no column form is evaluated in Ebo once for each distinct input, at roughly 0.3
milliseconds each, so it dominates a query over many distinct values.

String tests with a constant have a column form, on `?x` and on `STR(?x)`:
`CONTAINS`, `STRSTARTS`, `STRENDS`, `REGEX`, and `LANG(?x) = "en"`. A trigram
index over string literals serves `CONTAINS`, `STRSTARTS` and `STRENDS` with a
pattern of three bytes or more. It does not serve `REGEX`, case folding such as
`CONTAINS(LCASE(?x), "a")`, or IRI text under `STR`, which are read row by row.

The store keeps each shared IRI prefix once. A database written by an earlier
version has to be imported again.

A first measurement on generated data with one million quads, on a few cloud
CPU cores: import 1.8 s, a subject lookup 2 ms, a two-pattern join with a
filter 11 ms, a group of 500 with an average 0.2 s, peak server memory 240 MB.

## Test

```sh
cargo test --release -p ebo-cli --test ebo_db
```

It compares answers to queries and updates with Oxigraph on a generated graph.
