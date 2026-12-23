# Explain a reviewer decision

Ada needs reviewers for a submission called `q`. It covers graphs and logic. Reviewers must opt in, qualify as researchers and have two relevant papers. They can’t be authors or colleagues of an author.

## Collect the evidence

Start with the papers. You don’t yet know who passes the final policy.

```ebo
:: = <https://example.org/review/>.
ctx = snapshot(load("./review.ttl"), infer: subclass).
works = pattern(?r, ?w) {
    q { optedIn ?r; topic ?t }.
    ?r: Researcher.
    ?w { author ?r; topic ?t }.
}.
rows = match(ctx, works).
why(rows, r: bo, w: b1).
```

Look for **seven pairs and nine witnesses**. `?r` is a reviewer, `?w` a work and `?t` the shared topic. Bo appears even though the file calls Bo a Fellow. The file also declares Fellow a subclass of Researcher, and this snapshot permits that inference.

## Remove a topic

The first paper `b1` covers both topics. Turn off **logic**. Seven pairs still qualify, with eight witnesses. Now turn off **graphs**. The result falls to six pairs with seven witnesses.

<!--visual:proof-->

Turning off inference instead removes **both** of Bo’s papers. The facts about the papers haven’t changed. The reviewer’s type is now unproven. [Inspect the raw facts](playground.html#review) in **Project files**.

## Count papers and exclude conflicts

| Candidate | Topic matches | Papers | Decision |
| --- | ---: | ---: | --- |
| Bo | 3 | 2 | Eligible |
| Cy | 2 | 1 | Needs another paper |
| Di | 2 | 2 | Shares Ada’s employer |
| Eli | 2 | 2 | Eligible |

The library below packages the first query as `works(::q)`. Read the definition of `enough` first. It requires two **distinct** paper identifiers for each reviewer.

```ebo
...std::rdf::prelude.
:: = <https://example.org/review/>.
lib = src::"./queries/library.ebo".
s = snapshot(load("./review.ttl"),
    infer: subclass, complete: [::author, ::employer]).
enough = atLeast(lib::works(::q), 2, by: ?r, distinct: ?w).
colleague = pattern(?r) {
    q author ?a.
    ?a employer ?org.
    ?r employer ?org.
}.
authors = pattern(?r) { q author ?r. }.
rows = match(s, (lib::pool(::q) & enough) - colleague - authors).
whyNot(rows, r: ::cy).
whyNot(rows, r: ::di).
```

**Bo and Eli** remain. Look at the two rejection explanations. Cy misses the threshold. Di meets the threshold and fails the employer check.

> **Test the policy.** Lower the threshold to `1`. Cy now joins the result. Di still has a conflict. Change the first `whyNot` to `why` to inspect Cy’s support.

## State the assumption

`complete: [::author, ::employer]` says the author and employer lists are complete for this decision. It’s a promise from the caller. Ebo cannot discover a missing employer by looking at the file alone. [Why absence needs a boundary](why-evidence.html#when-does-absence-count).

Follow this query through [incremental edits](exchange.html) and then [rank only the eligible people](live.html).
