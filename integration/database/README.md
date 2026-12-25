# An RDF database written in Ebo

`ebo-db` is a SPARQL server whose store and query engine are the Ebo files in
this directory. Use it to see what Ebo can do as a database on your own data.

## Run it

```sh
cargo build --release -p ebo-db
target/release/ebo-db import data.db dataset.ttl more.nq.gz
target/release/ebo-db serve data.db
curl --data-urlencode 'query=SELECT * { ?s ?p ?o } LIMIT 10' http://127.0.0.1:7878/sparql
```

- `import` reads `.nt`, `.nq`, `.ttl`, `.trig`, `.rdf`, `.owl` and `.jsonld`, each
  optionally with `.gz`. It adds to the database unless you pass `--replace`.
  `--graph IRI` puts the triples of a file without graphs into that graph.
- `query data.db q.rq` runs one query and prints the time it took.
- `serve` listens on `127.0.0.1` only. It takes `--port`, `--workers`,
  `--union-default-graph` and `--writable`, which allows SPARQL updates. Other
  programs may read and change the database while it runs.
- `check` compares every file with its checksum. With `--inference` it also
  derives everything afresh and compares that with what is stored.
- `reason data.db --profile rdfs` chooses what the database derives. See below.
- `compact` writes the store again without terms that no quad uses any more. It
  also converts a database in the earlier format, `ebo.database.2`. Commits wait
  while it runs, and everything is in memory.
- `--program integration/database` runs the Ebo files from disk, so you can
  change the engine without rebuilding.

`GET /` reports the size of the store. `POST` and `GET /sparql` follow the
SPARQL protocol, with JSON, XML, CSV and TSV results.

## Use it from a program

The crate `crates/ebo-db` is also a library, which opens the database in your
own process. No server is needed, and many programs may open one directory,
also while `ebo-db serve` runs on it.

```rust
let db = ebo_db::Database::open("data.db")?;
db.update("INSERT DATA { <http://ex/a> <http://ex/p> 1 }")?;
let answer = db.query("SELECT * { ?s ?p ?o }")?;
```

`query` gives solutions, a boolean or triples, and `Answer::serialize` writes
them in any results or RDF format. `Database::open_with` takes `Options`, such
as `read_only`. Threads may share a `Database`.

From other languages, use the C functions of `include/ebo_db.h`, which the same
build puts in `target/release/libebo_db.so` (`.dylib` on a Mac):

```python
import ctypes
lib = ctypes.CDLL("target/release/libebo_db.dylib")
lib.ebo_db_open_v1.restype = ctypes.c_void_p
lib.ebo_db_query_v1.restype = ctypes.c_void_p
db = ctypes.c_void_p(lib.ebo_db_open_v1(b"data.db", 0, None))
found = lib.ebo_db_query_v1(db, b"SELECT * { ?s ?p ?o } LIMIT 10")
print(ctypes.string_at(found).decode())
lib.ebo_db_free_v1(ctypes.c_void_p(found))
lib.ebo_db_close_v1(db)
```

**Sharing.** A query sees everything that was committed before it started, by
any program. One update is committed at a time: the others wait for it, and an
`import`, `reason` or `compact` makes them wait until it is done. Queries never
wait for another program. A program sees commits by reading the log, and reads
the files again after another has merged the log into them or compacted the
database. Each program holds its own indexes of what is only in the log. The
directory must be on a local disk, where file locks work.

## Inference

```sh
target/release/ebo-db reason data.db --profile rdfs --shared http://example.org/schema
```

This derives what follows by the six RDFS rules of
`crates/ebo-runtime/src/reason/rules.ebo` (subclasses, subproperties, domains and
ranges), stores it, and from then on keeps it right in every import and update.
`--profile owl-rl` adds the rules of OWL 2 RL, listed as `databaseOwl` in the
same file. `--profile none` drops it.

With `owl-rl`, a contradiction does not stop an update. The graph gets
`?x <urn:ebo:logic:clash> "rule-name"`, which goes when its cause does. Equal
things (`owl:sameAs`) share their facts: see below. The datatype rules are missing, and so are
reflexive facts such as `p rdfs:subPropertyOf p` under `rdfs`. A transitive property is closed by
extending each new link by one link at a time: 1,000 links, which give 500,000
facts, take 13 s. Deleting from a long chain derives everything again.
Property chains are followed up to
three properties and keys (`hasKey`) up to two. What a list holds is worked out
in derived facts that queries do not see. Long lists are slow: a union of 80
classes takes about 4 s to derive.

Equal things are not handled by copying facts. `same.ebo` keeps a group for each
set of equal things with one representative, the derived facts name only that
one, and a query reads each under every name of its members. A literal is not a
name of a thing: `?x owl:sameAs "7"` is kept as a fact and replaces nothing. A
thing that is the same as itself is left unsaid unless stated. Two words of the
rules, such as `rdf:type` and `rdfs:subClassOf`, cannot be declared equal.
Groups only grow: a delete in a database that has any group derives everything
again, and so does a change to a group of the shared graphs.

To see why a fact is in a graph:

```sh
target/release/ebo-db why data.db --graph http://example.org/a \
    '<http://example.org/rex> a <http://example.org/Animal>'
```

It prints the rule and the premises, and theirs, down to stated facts. No proofs
are stored: the rules run backwards from the fact when you ask. It gives one
proof of the facts that may have several.

- Each graph reasons on its own facts plus those of the shared graphs, which you
  name with `--shared`, once for each (`default` is the default graph). None is
  shared unless you name it.
- A graph shows the facts you stated in it and whatever follows that uses at
  least one of them. What follows from the shared graphs alone is in each of
  those.
- Queries see derived facts. Add `inference=false` to a request, or
  `--no-inference` to `query`, to see stated facts only.
- Updates see derived facts in their `WHERE`, each operation those of the ones
  before it. Deleting a derived fact does nothing, because it still follows.
- A change that would derive more than `--limit` facts (100 million unless you
  say) is refused as a whole.
- No literal or triple term becomes a subject, and nothing inside a quoted triple
  is used.

An insert derives from the new facts only (but see equal things above). A delete takes away what had a
derivation through a deleted fact, then brings back what still follows (delete and
rederive). When that would take away more than half of all derived facts, it
derives everything again instead.

## What is Ebo and what is not

Ebo does the database work: `reason.ebo` derives, `store.ebo` sorts the quads into indexes,
`same.ebo` keeps groups of equal things,
`match.ebo` joins patterns and follows paths, `sparql.ebo` runs the operators,
`expression.ebo` and `terms.ebo` evaluate filters and functions, `group.ebo`
sorts and aggregates.

The Rust host in `crates/ebo-db/src` parses RDF and SPARQL, numbers
new terms, speaks HTTP, writes results, and looks after the files and the log.
The columns of numbers are handled by `std::columns`, which was added for this
database.

## How data is stored

**Terms.** Each term has one 64-bit identifier that never changes. Its top byte
says what it is. An `xsd:integer` below 10^12, an `xsd:boolean`, an `xsd:date`
without a zone and an `xsd:dateTime` that ends in `Z` are their own identifiers
when they are in their usual spelling. Every other term is a row in the term
files, which continue each other's numbers. A term that no quad uses stays until
`compact`, the only step that gives terms new numbers.

Each term file has a kind for every row, listed in `store.ebo`:

| Code | Kind | Code | Kind |
| --- | --- | --- | --- |
| 0 | blank node | 7 | double |
| 1 | IRI | 8 | float |
| 2 | string with a language | 9 | time with a zone |
| 3 | plain string | 10 | time without a zone |
| 4 | boolean | 11 | date without a zone |
| 5 | integer | 12 | anything else |
| 6 | decimal | 13 | triple term |

**Triple terms.** `<<( s p o )>>` is a term of its own, spelled from the three
terms in it, and the term file also lists their identifiers. A pattern with
variables inside a triple term finds the term first and then takes it apart.
Quoting a triple does not assert it.

**Quads.** The store is a list of layers. The oldest holds almost everything. Each
newer one lists the quads it adds and the quads it removes, in the orders SPO,
POS and OSP, and GSPO when it has named graphs. A layer with named graphs and at
most 16 graphs in all, the default graph included, starts every order with the
graph instead (GSPO, GPOS, GOSP). That takes about a fifth less space, and a
lookup across graphs is one range per graph. A layer never adds a quad that
is already there or removes one that is not, so reading needs no check for
repeats. Every column is packed on its own, as the first row of each value or as
codes of one, two or four bytes, whichever is smallest, and can still be read at
any row.

**Derived quads** are a second stack of layers (`derived-N`), and a quad is in
at most one stack. With inference on, the manifest says what is derived by. The
format is `ebo.database.4`. A database in `ebo.database.3` is still read, and
turns into format 4 when it is first opened for writing.

**Commits.** An update becomes a small layer. Its record, with what it derived,
goes to the log and is flushed to disk before the server confirms it. A query
keeps the layers it started with. In the background, a layer is merged with the
newer ones once those reach a quarter of its size, and the log is turned into
files once it has 16 MB (`--log-limit`).

**Files.** Term files (`terms-N`) and layers (`facts-N`) are safetensors files that
never change and are read in place. `CURRENT` names the manifest that lists them
with their checksums. After a crash, the server reads the manifest and replays
the log, without deriving anything again. Power loss can leave only the last record
incomplete. It was never confirmed and is dropped. A damaged record with whole
commits after it stops the program.

## Differences from other servers

- Numbers are spelled as the W3C tests expect, which differs by operation. SUM
  and AVG without `DISTINCT` write doubles as `3.21E4`, other arithmetic as
  `32100`. AVG, COALESCE and casts keep a point in whole decimals. TSV writes a
  double's exponent as a lower case `e`.
- Literals are kept as written. `"007"` and `"7"` are two terms, where
  Oxigraph stores one.
- Not supported: `SERVICE`, custom aggregates, and `LOAD`, which fails unless it
  says `SILENT`. Use the `import` command.
- A function that is not built in, such as a cast to another XSD type, is an
  error for each solution and does not stop the query.
- Inside `GRAPH ?g`, sub-queries with `LIMIT`, aggregates without `GROUP BY`,
  `MINUS` and patterns that use `?g` in `OPTIONAL` or `FILTER` run once for each
  graph, so they are slow with many graphs.
- `EXISTS` works in a filter, alone or with `&&`, `||` and `!`.
- Empty named graphs are not kept.
- A query has no time or memory limit of its own unless `--timeout SECONDS` or
  `--query-memory SIZE` sets one, on `query` and on `serve`. Both are checked
  between steps, so one large column operation finishes first. Queries that run
  at once share the memory count. Updates are not limited.

## Speed

Joins, scans and counting work on whole columns. A filter or function that has
no column form is evaluated in Ebo once for each distinct input, at roughly 10 to
130 microseconds each, so it can dominate a query over many distinct values.

Comparisons of `+`, `-`, `*` and unary minus over `xsd:integer` values have a
column form, with integer or decimal constants, and so do these and `/` over
`xsd:double` values. Exact division, other number types and functions such as
`ABS` do not.

String tests with a constant have a column form, on `?x` and on `STR(?x)`:
`CONTAINS`, `STRSTARTS`, `STRENDS`, `REGEX`, and `LANG(?x) = "en"`. A trigram
index over string literals serves `CONTAINS`, `STRSTARTS` and `STRENDS` with a
pattern of three bytes or more. It does not serve `REGEX`, case folding such as
`CONTAINS(LCASE(?x), "a")`, or IRI text under `STR`, which are read row by row.

The store keeps each shared IRI prefix once.

With RDFS over 1.8 million generated facts, deriving 4.1 million more takes about
10 s and 1.5 GB. A two-fact insert into that database takes about 40 ms and
deleting one data fact about 70 ms. Deleting a `rdfs:domain` that a large part of
the facts depends on takes about 5 s.

Measured on 2 million generated quads, on a few cloud CPU cores: the index takes
20.3 bytes a quad and all files 106 MB. Opening takes 0.1 s, inserting one quad
6 ms, a subject lookup 2 ms, a two-pattern join 4 ms and counting every quad
45 ms. Four unmerged layers make a full count about twice as slow and a subject
lookup about 15% slower.

## Test

```sh
cargo test --release -p ebo-db
```

It compares answers to queries and updates with Oxigraph on a generated graph,
and derived facts after random edits with a small closure written in the test.
