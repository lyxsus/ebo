# A claims database written in Ebo

An online shop asks two systems about order 7. The ERP says it shipped. The
warehouse says it is still on the shelf. Most databases keep whichever message
arrived last. This one keeps both, picks a current answer, and can say why.

It is a small version of [PolyView](https://github.com/lyxsus/polyview), with
the RDF store underneath also written in Ebo.

```sh
cargo build --release --locked -p ebo-cli --bin ebo
cd integration/polyview
ebo=../../target/release/ebo

$ebo apply main.ebo facts @orders.jsonl
$ebo apply main.ebo disputes @orders.jsonl
$ebo apply main.ebo checks @orders.jsonl
$ebo test tests.ebo
```

`facts` includes the status `"on the shelf"`, because the warehouse reported it
at 90% and the ERP at 80%. `disputes` shows both sides. `checks` suggests asking
the carrier, which the graph says can verify a status. Nothing is contacted.

Functions with several arguments take a JSON array. With `jq` you can build one
from the journal.

```sh
# Which things are documents? Nobody said so. It follows from two subclass links.
$ebo apply main.ebo ask "$(jq -sc '[., ["?x"], [["?x", "http://www.w3.org/1999/02/22-rdf-syntax-ns#type", "urn:shop:Document"]]]' orders.jsonl)"

# Why did the ERP's report lose?
$ebo apply main.ebo explain "$(jq -sc '[., ["urn:shop:order-7", "urn:shop:status", "\"shipped\""]]' orders.jsonl)"
```

The second command answers `outranked at 80%` and cites the ERP's claim.

## How it works

```text
journal -> claims -> fold -> rules -> indexed facts -> answers
```

| File | What it does |
| --- | --- |
| [journal.ebo](journal.ebo) | Checks each new activity and expands the journal into positive and negative claims. |
| [view.ebo](view.ebo) | Resolves claims into current facts. Explains facts and lists disputes. |
| [rules.ebo](rules.ebo) | Applies RDFS rules until nothing new follows, remembering the premises. |
| [query.ebo](query.ebo) | Joins triple patterns, starting with the ones that match least. |
| [store.ebo](store.ebo) | Keeps a term dictionary and three sorted indexes in packed buffers. |
| [main.ebo](main.ebo) | The functions you call. |

The journal is the only state. Everything after it is rebuilt on each call.

- **Conflicts.** Claims of the same triple reinforce each other, so 80% and 75%
  together give 95%. As in PolyView, this counts claims, so one source repeating
  itself also adds up. A property declared `owl:FunctionalProperty` keeps the
  value with the highest combined confidence. A tie goes to the newer claim.
- **Retraction.** A denial removes exactly one triple, however many sources
  assert it. Rules run after this step, so conclusions drawn from the triple
  disappear as well.
- **Undo.** Undoing an activity adds the opposite claims. An undone denial stops
  counting. Undoing a claim denies that triple for every source, as in PolyView.
- **History.** `factsAt` rebuilds the picture at an earlier time.

To keep the journal on disk with checked, atomic appends, use Ebo's state host.
Each call submits one activity. `base` is the number of activities so far.

```sh
$ebo app state main.ebo /tmp/orders "{\"id\": \"r0\", \"base\": 0, \"event\": $(sed -n 1p orders.jsonl)}"
```

## What is written in Ebo

The dictionary, indexes, range scans, join ordering, inference, conflict
resolution and explanations are Ebo code. They call Ebo's general built-ins for
sorting, grouping, maps, regular expressions and byte buffers, which are
implemented in Rust. JSON input and files on disk are also handled by the host.

Nothing here uses Ebo's built-in graphs, `match`, `infer:` or SPARQL. The
[Rust test](../../crates/ebo-cli/tests/polyview.rs) uses them as an independent
reference: on random graphs with cycles, both engines must infer the same RDFS
closure and return the same join results.

PolyView has much more: a durable quad store, tenants and access control, valid
time, SHACL, jobs and a real planner. `checks` stands in for the planner with a
single query.

## How much it can hold

Measured with a release build on a 4-core Linux container. Each order has four
claims, a tenth of them are disputed, and one more fact per order is inferred.

| Current facts | Rebuild from the journal | Peak memory |
| ---: | ---: | ---: |
| 5,000 | 5 s | 1.0 GB |
| 10,000 | 14 s | 2.0 GB |
| 20,000 | 27 s | 3.9 GB |

Around 21,000 facts it stops with an error, because an Ebo list expression is
limited to 65,536 items and the dictionary needs three per fact. A query with one
pattern takes about 5 ms once the index is built, at 5,000 and at 15,000 facts.
Each command rebuilds the index first. Joins cost about 2 ms per row.

These changes to Ebo would help most, in this order.

1. **Share lists instead of copying them.** Reading a list variable copies the
   list. That is why the indexes are tensors and why there is so much care about
   what a function captures.
2. **Release a block's variables when it finishes.** Every evaluated `{ }` block
   keeps its surroundings until the program ends.
3. **Build a map from a list in one step.** Adding keys one at a time copies the
   map each time, so the dictionary uses sorting and binary search.
4. **Compare strings with `<`.** The dictionary sorts two-element lists instead.
5. **Raise the 65,536-item limit** on list expressions.
