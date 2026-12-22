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
