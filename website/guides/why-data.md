# Why facts have identities

What exactly would you lose if a reader “cleaned up” your data? Try asking it to remove one employer, reconstruct an itinerary or tell two sources apart. Each task protects a different distinction.

These design chapters explain observable behavior through examples and tradeoffs. They offer a rationale you can test. See [architecture](architecture.html) for how the runtime implements these choices.

## Why start with RDF?

A directory might store Bo’s lab as a nested object. The review service stores the same lab under the author. Are they the same organization? Two copies of the same text can’t settle that.

Give the lab one identifier. Each source can publish its own relationship to that lab. A query can join through that identifier without knowing either source’s table layout. RDF gives Ebo a vocabulary for these statements and an interchange format independent of the evaluator.

The price is that **the author must choose what names denote**. Two identifiers can describe the same real lab. Reusing a name for different labs creates false joins. Start with [a record](data.html), then deliberately give two organizations different names.

## Why exact concatenation?

Suppose `org::` expands to `<https://example.org/dept#>`. Adding a slash before `lab` would mint a different identifier. Removing a trailing slash from someone else’s base could do the same. There is no universal separator that works for paths, fragments and URNs.

Ebo appends exactly the local name. A base spelling error can therefore be a valid but wrong name. The benefit is reproducibility. An explicit vocabulary keeps the terms stable when a file moves. If you omit it, a standalone file uses its absolute file URL followed by `#`. That can expose your local directory. Choose a [package base](modules.html#give-every-clone-the-same-identity) before sharing the graph across machines.

[Compare default and explicit qualification](playground.html#names/defaults.ebo). Use a module instead when you need a closed list of permitted names.

## Why can the same fact appear twice?

```ebo
:: = <urn:feed:>.
g = graph {
    bo employer lab.
    bo employer lab.
}.
jobs = match(snapshot(g), pattern(?office) {
    bo employer ?office.
}).
```

A set of triples answers **one job**. The file contains two occurrences. Counting identical input lines as two employers would make a duplicated import fail a one-employer policy. Discarding the occurrences entirely would make it impossible to reconstruct the file or retract just one source.

Use [roundtrip](data.html#try-the-two-round-trips) for the original text and [assertion journals](exchange.html#journal-and-recovery) for source-specific edits. A new graph containing the same triples needn’t preserve either kind of history.

## Why two ways to put values together?

A set of train stops and a journey can contain the same stations. Only one has a direction and can revisit the first station. In a record, `stops a, b, a` describes two distinct values. `stops [a, b, a]` describes a list with three positions. In an expression, the same brackets construct a list value.

An RDF list costs more triples because each position needs a cell and a link. That cost buys visible order and interoperable traversal. For large numerical arrays, use [dense tensors](binary.html) where position and layout matter.

## Why scope blank nodes to a load?

A label like `_:room` is a local way to refer to something twice. Two independently loaded files can use the same label for unrelated rooms. Treating the label as global would connect them accidentally. Allocating a new node for each occurrence would instead split one room into two.

Ebo shares one scope across a dataset’s graphs. Reusing a linked instance can preserve the scope. A fresh instance gets fresh nodes. [Run the instance comparison](playground.html#names/instances.ebo). If different producers must agree on a room, give them a shared IRI.

## Why preserve spelling and direction?

An account number written as `"01"^^xsd::integer` can denote the same number as `1`. A source audit can still distinguish the terms. Normalizing on input would make an exact query miss the original. The cost is that numeric equality needs an appropriate value-level operation. Similarly a language tag or writing direction carries information a plain string cannot recover. [Inspect typed terms](playground.html#queries/dataset.ebo).

## Why separate graphs, statements and claims?

A survey can report a job that a directory disputes. Taking a silent union would hide who said what. An empty corrections graph might mean the feed is present and has no corrections. Dropping its name makes that indistinguishable from a missing feed.

Named graphs make the choice of view explicit. A triple term lets a source describe a claim without asserting it. A reifier gives one report a name, so two reports about the same triple can have different dates. [Follow the two reports](playground.html#data/sources.ebo). The tradeoff is that readers have to select graphs and choose an export format that can carry those distinctions.

## Why keep a data-only entry?

A receiver may want to index a program, describe a model or validate a message from another party. If reading a graph could follow an import or run an expression, simple inspection would acquire effects. The dataset entry accepts facts and concrete vocabularies only. An [encoded expression](playground.html#data/program.ebo) stays a description. Invocation is a separate operation with its own requirements.

This separation makes some mistakes noisy. A definition in a dataset fails even if it is pure. It also means that a sender can’t make a graph executable merely by naming an action.
