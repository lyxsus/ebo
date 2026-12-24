# Match a pattern, then combine it

A reading list has one row per book. A subject index has one row per book and topic. The difference is a choice about which names to keep.

## Choose the columns

```ebo
:: = <urn:books:>.
s = snapshot(graph {
    atlas { topic maps, music }.
    songs topic music.
}).
index = pattern(?book, ?topic) { ?book topic ?topic. }.
entries = match(s, index).
books = match(s, project(index, ?book)).
```

The index has **three rows**. The projection has **two**. `project` keeps selected columns and groups identical answers. Both results have three witnesses.

## Join on a shared name

```ebo
:: = <urn:books:>.
s = snapshot(graph {
    ada likes maps.
    atlas { topic maps, music }.
    songs topic music.
}).
interests = pattern(?topic) { ada likes ?topic. }.
index = pattern(?book, ?topic) { ?book topic ?topic. }.
picks = match(s, interests & index).
```

The `&` joins on every shared output name. Only **atlas, maps** fits both patterns. In SQL terms this is a natural join. In Ebo the shared names are visible in the pattern headers.

> **Break the join.** Rename both appearances of `?topic` in `interests` to `?interest`. With no shared column, every row on one side can pair with every row on the other. Now even the songbook appears.

## One paper or two?

A conference wants reviewers familiar with graphs and logic. Bo and Cy have written about both on a single paper. Di and Eli each covered them on separate papers. Should they count?

<!--visual:join-->

Here’s the difference in source. The sample loads the conference’s [bundled Turtle file](https://github.com/lyxsus/ebo/blob/main/examples/review.ttl). The `$t` inside the pattern uses the value supplied to `onTopic`.

```ebo
:: = <https://example.org/review/>.
s = snapshot(load("./review.ttl")).
pool = pattern(?r) { q optedIn ?r. }.
onTopic(t) = pattern(?r, ?w) {
    ?w { author ?r; topic $t }.
}.
g = onTopic(graphs).
l = onTopic(logic).
same = match(s, pool & project(g & l, ?r)).
apart = match(s, pool & project(g, ?r) & project(l, ?r)).
```

In `same`, both `?r` and `?w` must agree. In `apart`, each side has already hidden the paper before the join. Only the reviewer has to agree. This is why [projection order matters](why-evidence.html#when-can-i-hide-a-variable).

## Add an alternative or exclude a row

Use `|` between compatible patterns for alternatives. Use `-` to exclude matches on shared columns. Before concluding someone has no conflict, ask **how complete is the list of conflicts?** The [review policy](review.html) makes that assumption explicit.

## Count memberships without counting proofs twice

Open [the directory](playground.html#scopes/directory.ebo). The pattern returns distinct person and team pairs. `std::collections::rowRecords` turns each into a record with `fields` and `witnesses`. Project fields after deciding whether you need the count. Keep the original rows to inspect full proofs.

`rowTensors` hands the same answers to tensor code without a record for each row. It gives one vector per column: the numbers of a numeric column, and otherwise positions in a list of `terms` that all columns share. `tensorGraph(terms, subjects, predicate, objects)` goes the other way. Integer objects are positions in `terms`, and floating objects become numbers. [This program](playground.html#features/relations.ebo) does both.

`groupByKey` retains input order within each group. `indexByKey` requires a unique scalar key. A person in two teams breaks the person index, even though both memberships are valid. `uniqueKeys` follows RDF term order and rejects unstable blank node keys.

`graphDelta` stores both default graph snapshots plus inserted and removed membership. `applyDelta` checks base membership, then selects the destination. Use `reverseDelta` to return. This is an in-memory snapshot operation. It does not confer write access or compare source revisions.

## Comprehensions and persistent maps

`[x * y for x in [2,3] for y in [1,2] if x > y]` yields `[2, 3, 6]`. Each generator can depend on earlier bindings. A list retains duplicates, a query yields one record per answer with fields and witness count, and a map yields key/value records. Generators share a limit of 16,777,216 items per comprehension.

In the directory, updating a rate with `put` leaves the original map available. Both maps share the parts of a sorted tree that did not change. `get` returns a tagged Some or None. Keys must have stable scalar identity.

Use `compactDelta` to retain changed triples and two membership digests instead of snapshots. Applying it checks both digests. The patch preserves membership within the same blank node scope. Keep source snapshots when exact assertion origins matter.
