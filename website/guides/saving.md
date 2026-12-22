# Save a graph with its proofs

Ada and Bo each joined a library branch, and a rule gives every member a card. You want to hand someone the memberships, the cards and the reason for each card in one file.

## Put facts, rules and proofs in one graph

```ebo
:: = <urn:library:>.
meta:: = <urn:ebo:logic:>.
card = rule([[?person, joined, ?branch]],
            [?person, has, libraryCard]).
policy = theory([card]).
source = snapshot(graph { ada joined west. }).
run = derive(source, policy).
proof = evidenceFor(run, [ada, has, libraryCard]).
record = conclusions(run) | reflect(policy) | reflect(proof).
status = match(snapshot(record), pattern(?status) {
    ?proof { meta::kind meta::Evidence; meta::status ?status }.
}).
```

Look for **49 triples** in `record`. Two are the membership and the card. The rest describe the rule and the proof. `|` joins two graphs, and [reflect](functions.html#fn-reflect) turns a rule or a proof into triples you can query. The last query finds one proof, marked `Proved`.

`conclusions` includes the starting facts. `evidenceFor` explains one fact, so a graph with several derived facts needs one call for each.

## Write it to a file

The browser can’t write files. From a [built checkout](install.html), look at the [starting data](https://github.com/lyxsus/ebo/blob/main/integration/general/members.ebo). The default graph holds the memberships. The named graph `survey` holds a quoted claim that Bo joined North, and `pending` is empty.

[cards.ebo](https://github.com/lyxsus/ebo/blob/main/integration/general/cards.ebo) defines `save`. It uses [iterate](functions.html#fn-iterate) to add one proof per card and returns the result as triples to insert. The host commits them to a [versioned database](execution.html#versioned-rdf-database).

```sh
mkdir library
cp integration/general/members.ebo integration/general/cards.ebo library
cp integration/general/check-cards.ebo library
target/debug/ebo db commit library/library.db 0 library/members.ebo
target/debug/ebo dataset write library/library.db 1 library/cards.ebo save '{}'
target/debug/ebo db show library/library.db head > library/saved.ebo
target/debug/ebo export --format trig library/saved.ebo > library/saved.trig
```

Revision 1 is what you were told. Revision 2 adds two cards, the rule and two proofs, **75 triples** in all. Both revisions stay in the database, so you can still see which facts came first.

## Save one result directly

`ebo save` does the same in one step for a derivation, a proof or a `why` answer. It writes a new TriG file with your source facts, the new facts in one named graph and every proof in another.

```sh
target/debug/ebo save examples/logic/rules.ebo run library/review.trig
```

## Choose a format

| What you need to keep | `ebo`, `trig` | `nquads` | `turtle`, `ntriples` |
| --- | --- | --- | --- |
| Facts, conclusions, rules and proofs | Yes | Yes | Yes |
| Named graphs | Yes | Yes | No |
| Empty named graphs | Yes | No | No |
| Quoted triples and claims about them | Yes | Yes | Yes |

`ebo export` stops with `D004` when a format would lose part of the data. This example needs Ebo or TriG because of `pending`. `load` reads Ebo and TriG files. Loading TriG drops empty named graphs, so keep `saved.ebo` if you need those.

Every format forgets repeated statements, comments and source positions. [Compare the round trips](data.html#try-the-two-round-trips) if you need those.

## Check a saved proof

A saved proof is a description. Anyone can edit it, so Ebo never accepts it as evidence. Use it to see the claimed reason, then derive the answer again from facts and rules you trust.

```sh
target/debug/ebo run --select reasons library/check-cards.ebo
target/debug/ebo run --select checks library/check-cards.ebo
```

The first command reads the proofs and lists Ada with West and Bo with East. The second derives every saved card again from `members.ebo` and prints `[true,true]`.

> **Forge a card.** Add this line to `library/saved.ebo` and run the second command again. The last check becomes `false`.
>
> `<urn:library:cy> <urn:library:has> <urn:library:libraryCard>.`

## Know the limits

- `derive` accepts only triples made of three IRIs. A name in quotes, a number, a blank node or a quoted triple in the graph it reads stops it with `K001`. Keep those in a named graph, as `survey` does here.
- `|` joins default graphs. The conclusions and proofs therefore share the default graph with your facts. Use the earlier revision to tell them apart.
- A proof records its rule by position. Save the theory beside it, as `cards.ebo` does, and keep the order of the rules.
- Facts inferred by a [snapshot profile](reasoning.html#choose-how-far-to-infer) are explained by `why`. Turn its answer into a graph with `reflect(why(rows))`, or write it to a file with `ebo save`.

To send a colleague a small certificate for one query, use [proof replay](proofs.html#pass-a-certificate-between-processes).
