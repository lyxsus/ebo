# Build a database that keeps both sides

A shop asks two systems about order 7. One says it shipped. The warehouse says it is still on the shelf. Most databases keep whichever message arrived last. This one keeps both, picks a current answer and can tell you why.

## Let the claims compete

Each claim names its source and how sure that source is.

```ebo
...std::prelude.
...std::collections.
claims = [
    (value: "shipped", source: "erp", confidence: 80),
    (value: "on the shelf", source: "warehouse", confidence: 90)
].
combine(items) = {
    miss(rest, i) = rest * (1 - items[i]::confidence / 100).
    pub sure = 1 - iterate(1, count(items), miss).
}::sure.
sides = [
    (value: g::key, sure: combine(g::items)) for g in groupByKey(claims, "value")
].
best = max([s::sure for s in sides]).
current = [s::value for s in sides if s::sure == best].
```

The current answer is **on the shelf**, at 90%. Both claims are still in `sides`. Claims that agree strengthen each other. If two sources are 80% and 75% sure, the chance that both are wrong is 20% of 25%, so together they reach 95%. This treats every claim as independent. A source that repeats itself would count twice.

> **Ask the carrier.** Add a comma after the warehouse claim, then `(value: "shipped", source: "carrier", confidence: 75)`. Run again. The answer becomes “shipped”.

## Run the whole database

The [complete example](https://github.com/lyxsus/ebo/blob/main/integration/polyview/README.md) stores RDF, and its storage, joins and inference are all written in Ebo. From a [checkout](install.html), build it and ask three questions about the same order.

```sh
cargo build --release --locked -p ebo-cli --bin ebo
cd integration/polyview
../../target/release/ebo apply main.ebo facts @orders.jsonl
../../target/release/ebo apply main.ebo disputes @orders.jsonl
../../target/release/ebo apply main.ebo checks @orders.jsonl
```

`facts` prints the current picture, including the status `"on the shelf"`. `disputes` lists both sides with their sources. `checks` suggests asking the carrier, because the graph says a carrier can verify a status. It doesn’t contact anyone.

Now ask why the other report lost. With `jq` installed, you can add a question to the journal in one line.

```sh
../../target/release/ebo apply main.ebo explain "$(jq -sc '[., ["urn:shop:order-7", "urn:shop:status", "\"shipped\""]]' orders.jsonl)"
```

The answer says `outranked at 80%` and cites the shop system’s claim.

## Follow a fact through the database

`orders.jsonl` is the journal, with one activity per line. It is the only thing the database stores. Each command rebuilds the rest from it. Each step links to its code.

| Step | What happens |
| --- | --- |
| [Check](https://github.com/lyxsus/ebo/blob/main/integration/polyview/journal.ebo) | Refuse an activity with a repeated id, an earlier time or a broken triple |
| [Resolve](https://github.com/lyxsus/ebo/blob/main/integration/polyview/view.ebo) | Combine the claims and choose one value where only one is allowed |
| [Infer](https://github.com/lyxsus/ebo/blob/main/integration/polyview/rules.ebo) | Apply RDFS rules until nothing new follows, and remember the premises |
| [Index](https://github.com/lyxsus/ebo/blob/main/integration/polyview/store.ebo) | Number each term and keep three sorted indexes in packed buffers |
| [Answer](https://github.com/lyxsus/ebo/blob/main/integration/polyview/query.ebo) | Join triple patterns, starting with the one that matches least |

Nothing in the journal is ever edited. To take something back, you add an activity that denies a triple or undoes an earlier activity. Rules run after that step, so conclusions drawn from the old triple disappear too. `factsAt` rebuilds the picture at an earlier time.

## Know what it is for

This is an example to read and change. It holds about 75,000 current facts. Every command rebuilds them from the journal, which takes about 9 seconds for 20,000 facts and 32 seconds for 75,000. [See the measurements](https://github.com/lyxsus/ebo/blob/main/integration/polyview/README.md#how-much-it-can-hold).

To store your own RDF, use the [versioned database](execution.html#versioned-rdf-database) that comes with Ebo. The example’s tests use Ebo’s built-in RDF engine as a reference and compare inferences and joins on random graphs.
