# Save a graph with its proofs

Ada and Bo each joined a library branch, and a rule gives every member a card. You want to hand someone the memberships, the cards and the reason for each card in one file.

## Turn proofs into triples

```ebo
:: = <urn:library:>.
logic:: = <urn:ebo:logic:>.
card = rule([[?person, joined, ?branch]],
            [?person, has, libraryCard]).
source = snapshot(graph { ada joined west. bo joined east. }).
cards = derive(source, theory([card])).
record = conclusions(cards) | reflect(cards).
reasons = match(snapshot(record), pattern(?person, ?branch) {
    ?fact { logic::subject ?person; logic::support ?use }.
    ?use logic::input ?slot.
    ?slot logic::value ?given.
    ?given logic::object ?branch.
}).
```

Look at `reasons`. Ada has a card because of **West** and Bo because of **East**. [reflect](functions.html#fn-reflect) describes the rule and every proof as triples, and `|` joins them to the facts. The query then follows a saved proof from a card back to the membership it used.

## Save everything to one file

The browser can’t write files, so continue from a [built checkout](install.html). The [starting data](https://github.com/lyxsus/ebo/blob/main/integration/general/members.ebo) has the two memberships, a named graph `survey` with a quoted claim that Bo joined North, and an empty graph called `pending`. [cards.ebo](https://github.com/lyxsus/ebo/blob/main/integration/general/cards.ebo) holds the rule and names the result `cards`.

```sh
mkdir library
cp integration/general/members.ebo integration/general/cards.ebo library
cp integration/general/check-cards.ebo library
target/debug/ebo save library/cards.ebo cards library/saved.trig
```

`ebo save` takes a program, the name of a result and a new file. It never replaces a file. Open `saved.trig` to find four parts.

| Part of the file | What it holds |
| --- | --- |
| Default graph | The two memberships, as you wrote them |
| `survey` and `pending` | Your named graphs, with the quoted claim intact |
| `<urn:ebo:logic:conclusions>` | The two cards that the rule added |
| `<urn:ebo:logic:proofs>` | The rule and a proof for each card |

The result can be a derivation, one `evidenceFor` answer or [`why` over rows](review.html). For a query, save `why(rows)` to keep the reason for every row.

## Check a saved proof

A saved proof is a description. Anyone can edit the file, so Ebo never accepts it as evidence. Read it to see the claimed reason, then derive the answer again from facts and rules you trust. [check-cards.ebo](https://github.com/lyxsus/ebo/blob/main/integration/general/check-cards.ebo) does both.

```sh
target/debug/ebo run --select reasons library/check-cards.ebo
target/debug/ebo run --select checks library/check-cards.ebo
```

The first command lists Ada with West and Bo with East. The second derives every saved card again from `members.ebo` and prints `[true, true]`.

> **Forge a card.** In `saved.trig`, add this line inside the conclusions graph and run the second command again. The last check becomes `false`.
>
> `<urn:library:cy> <urn:library:has> <urn:library:libraryCard> .`

## Choose another format

`ebo save` writes TriG. To convert data that you keep in an Ebo file, use [`ebo data export`](data.html#try-the-two-round-trips).

| What you need to keep | `ebo`, `trig` | `nquads` | `turtle`, `ntriples` |
| --- | --- | --- | --- |
| Named graphs | Yes | Yes | No |
| Empty named graphs | Yes | No | No |
| Quoted triples and claims about them | Yes | Yes | Yes |

An export stops with `D004` when the format would lose part of the data. No format keeps repeated statements, comments or source positions.

## Know the limits

- The proofs graph names each loaded file relative to your project folder, with a digest of its content. File IRIs in your own data stay as they are.
- `derive` accepts only triples made of three IRIs. A name in quotes, a number, a blank node or a quoted triple in the graph it reads stops it with `K001`. Keep those in a named graph, as `survey` does here.
- [`load`](functions.html#fn-load) keeps empty named graphs in TriG. You can still find `pending` with `graphEntries` after reloading the file.
- A proof lists the direct reasons from the round in which a fact first appeared. [Read what a derivation keeps](logic.html#meaning).

To keep several versions, [import the file into a versioned database](execution.html#versioned-rdf-database). To send a colleague a small certificate for one query, use [proof replay](proofs.html#pass-a-certificate-between-processes).
