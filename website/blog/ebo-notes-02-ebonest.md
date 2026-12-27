---
title: Why did the database make 960,000 pairs?
date: 2026-12-27
summary: Inside Ebonest, from a bad join order to 30 million quads, incremental inference, compressed storage and the problem of publishing one coherent skill.
---

I have 80 instruments and 100 observations. Five observations passed calibration. I’d like all combinations of an instrument and a calibrated observation.

How many pairs do I need to make?

Four hundred. Our database could quite happily make eight thousand first.

## The most expensive word in the query

Repeat that in 120 separate laboratories. Each laboratory gets a *named graph*. In RDF a fact has a subject, a predicate and an object. Give that fact a graph name and you have a quad. In this example the graph name tells us which facts belong together.

Here’s the shape of the query, with invented names for the relationships in our synthetic test. An observation in one lab mustn’t qualify an instrument in another.

```sparql
SELECT (COUNT(*) AS ?pairs) WHERE {
  GRAPH ?lab {
    ?run <urn:anchor> ?seed .
    ?run <urn:instrument> ?instrument .
    ?run <urn:observation> ?observation .
    ?observation <urn:calibration> ?record .
  }
}
```

Which pattern should we start with? Eighty is smaller than a hundred. Unfortunately, the interesting word is *calibrated*. It’s much cheaper to find the five observations first. A count of all the calibration statements won’t tell you that either. Each graph in the test had another 300 irrelevant edges of the same kind.

<figure class="plot" id="joins">
<div class="research-panels">
<svg viewBox="0 0 284 182" width="284" height="182" role="img" aria-label="Make all 80 by 100 pairs">
<text x="8" y="20" font-size="17" font-weight="500" fill="var(--ink)" text-anchor="start">Pair, then filter</text>
<rect x="14" y="34" width="256" height="96" rx="5" fill="var(--line)" opacity="0.5"/>
<rect x="14" y="34" width="256" height="96" rx="5" fill="var(--series-2)" opacity="0.7"/>
<path d="M26.8 34L26.8 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M39.6 34L39.6 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M52.400000000000006 34L52.400000000000006 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M65.2 34L65.2 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M78 34L78 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M90.80000000000001 34L90.80000000000001 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M103.60000000000001 34L103.60000000000001 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M116.4 34L116.4 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M129.2 34L129.2 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M142 34L142 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M154.8 34L154.8 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M167.60000000000002 34L167.60000000000002 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M180.4 34L180.4 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M193.20000000000002 34L193.20000000000002 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M206 34L206 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M218.8 34L218.8 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M231.60000000000002 34L231.60000000000002 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M244.4 34L244.4 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M257.20000000000005 34L257.20000000000005 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 46L270 46" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 58L270 58" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 70L270 70" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 82L270 82" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 94L270 94" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 106L270 106" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 118L270 118" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<text x="142" y="162" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">80 × 100 = 8,000 pairs</text>
</svg>
<svg viewBox="0 0 284 182" width="284" height="182" role="img" aria-label="Keep five of 100 columns">
<text x="8" y="20" font-size="17" font-weight="500" fill="var(--ink)" text-anchor="start">Filter, then pair</text>
<rect x="14" y="34" width="256" height="96" rx="5" fill="var(--line)" opacity="0.5"/>
<rect x="14" y="34" width="12.8" height="96" rx="5" fill="var(--series-4)" opacity="0.7"/>
<path d="M26.8 34L26.8 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M39.6 34L39.6 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M52.400000000000006 34L52.400000000000006 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M65.2 34L65.2 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M78 34L78 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M90.80000000000001 34L90.80000000000001 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M103.60000000000001 34L103.60000000000001 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M116.4 34L116.4 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M129.2 34L129.2 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M142 34L142 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M154.8 34L154.8 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M167.60000000000002 34L167.60000000000002 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M180.4 34L180.4 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M193.20000000000002 34L193.20000000000002 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M206 34L206 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M218.8 34L218.8 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M231.60000000000002 34L231.60000000000002 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M244.4 34L244.4 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M257.20000000000005 34L257.20000000000005 130" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 46L270 46" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 58L270 58" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 70L270 70" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 82L270 82" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 94L270 94" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 106L270 106" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<path d="M14 118L270 118" stroke="var(--paper)" stroke-width="1" stroke-linecap="round"/>
<text x="142" y="162" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">80 × 5 = 400 pairs</text>
</svg>
</div>
<figcaption>One anchor in the synthetic query. Each tile stands for 50 pairs. Across 120 graphs the two orders produce 960,000 or 48,000 pairs before any remaining checks.</figcaption>
</figure>

**Ebonest** is the database we separated from Ebo. Its SPARQL planner is written in Ebo. The planner decides in which order to look up and combine the matching facts. We let the planner look one join further into a query with named graphs, sampling a bounded number of candidate bindings. Those estimates can change the order of the work. Every solution still has to pass the full query.

The original query had four patterns and the fixture contained 58,320 quads. The earlier build refused it with both 32 and 64 MiB of query memory. A manually reordered subquery worked in 32. That was a useful clue. With the new planner the ordinary query ran in 32 too. All 18 combinations of query and budget in the test passed, along with 22 separate semantic checks.

<figure class="plot" id="querytime">
<div class="research-panels">
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Correlated query">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Correlated query</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Earlier build</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">56.158</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="254.58293333333333" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">New build</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">13.110</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="59.432" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Fixed graph">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Fixed graph</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Earlier build</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">4.507</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="204.31733333333332" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">New build</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">5.026</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="227.84533333333331" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
</div>
<figcaption>Median warm local HTTP times in milliseconds. Ten requests per build and query with a 512 MiB allowance. Each chart has its own scale.</figcaption>
</figure>

At the larger budget the correlated query was 4.28 times as fast. You can see why I’m reluctant to put “4.28× faster” on a database. Ask about one fixed graph and the newer build took 11.5% longer. These measurements compare two integrated builds. The manually pruned query still beat both automatic plans.

## What happens when you change one fact?

Suppose I withdraw a calibration record. Which answers disappear? Perhaps none. A second record might support exactly the same conclusion. Delete that one too and I’d quite like the answer to go away.

```graph A synthetic dependency example. Withdrawing the first observation leaves another justification. The second withdrawal changes the result.
digraph {
 a [label="Reading A"]
 b [label="Reading B"]
 c [label="Observation qualifies" class="strong"]
 d [label="80 pairs for this observation"]
 e [label="Unrelated lab"]
 f [label="Unchanged results"]
 a -> c [style=dashed label="withdrawn"]; b -> c [label="still valid"]; c -> d [label="one of five"]; e -> f
}
```

We built a dependency index and compared its output with an independent full calculation on 60,000 synthetic assertions. Across 120 sparse edits the incremental algorithm ranked 453 contributions. Starting over each time ranked 7,207,159. After every transaction we compared the actual set of facts added and removed.

<figure class="plot" id="sparse">
<div class="research-panels">
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Initial work · ms">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Initial work · ms</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Full calculation</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">11.41</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="32.66863157894737" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Build index</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">89.89</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="257.36926315789475" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="120 sparse edits · total ms">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">120 sparse edits · total ms</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Full rebuilds</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">811.75</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="269.26341463414633" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Incremental updates</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">2.46</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="0.8160000000000001" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
</svg>
</div>
<figcaption>A dependency index costs more to build. The payoff depends on how often you edit. These are local timings for a synthetic computation in memory.</figcaption>
</figure>

That’s a measurement of one algorithm in memory. Building the index cost almost eight times as much as calculating the initial answer. If you’re never going to change anything, I have a suggestion.

There’s also an opt-in persistent version. It writes the changes to a named graph and the revision describing them in one transaction. It has explicit limits on the history it will replay. A change with enough dependants can still involve almost everything.

In a separate inference test, deleting a fact in one of sixteen graphs used to trigger a full rebuild when local rederivation exceeded its budget. For deletions we can establish are local, rebuilding just the affected graphs took 642 ms instead of 1,885 ms in that case. Shared changes still need the wider calculation. We tried parallel rebuilding too. On a four-graph workload one worker took 1.22 seconds, two took 1.42 and four took 0.97. The second worker appears to have brought paperwork.

## Getting thirty million facts onto disk

I don’t want the first thirty-nine batches of an import to become somebody’s database if the fortieth contains a syntax error. We can write immutable pieces as we go and make the whole import visible in one operation. In particular, a blank node mentioned again in the next batch of the same document must still be the same node.

```graph One synthetic import. The rows become visible together. Repacking changes the physical layout. Each of the four indexes was decoded and checked independently.
digraph {
 a [label="30 million quads\n40 batches"]
 b [label="Publish once\n40 layers"]
 c [label="Repack\n1 layer" class="strong"]
 d [label="SPO"]; e [label="POS"]; f [label="OSP"]; g [label="GSPO"]
 a -> b [label="108.49 s import"]; b -> c [label="23.07 s"]; c -> {d e f g}
}
```

On this synthetic workload streaming import peaked at 538 MiB of resident memory. Repacking peaked at 1,117.5 MiB. We decoded every persisted tuple in each index order. That’s 120 million checks on 30 million facts. We haven’t tested a hundred million distinct facts here.

S, P, O and G stand for subject, predicate, object and graph. Keeping several orders lets you start from the part you know. It also gives you several opportunities to store a fact incorrectly. The independent check looked for duplicates and omissions as well as the right counts.

In a different million-row import, remembering the previous batch’s vocabulary cut exact dictionary searches from 902,671 to 2,509. Median import time fell from 2.653 to 2.504 seconds. On a smaller fixture with unique subjects and objects the cache actually cost 2.54%. The parser, indexes and durable writes were apparently still there.

## Which compression ratio would you like?

Ebonest can seek into compressed dictionaries and packed columns. Two named graphs with identical contents can also share a physical payload while keeping their own graph names. On two deliberately repetitive fixtures that optional layout saved 60.4% and 24.4% of the initial bytes respectively. You’d have a hard time getting that saving out of unique graphs.

A codec change shrank one frame from 16,462 to 5,626 bytes. That saved 65.8% on the frame and 1.1% on its enclosing part.

<figure class="plot" id="storage">
<div class="research-panels">
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Space saved">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Space saved</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">One frame</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">65.8%</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="178.976" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Enclosing part</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">1.1%</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="2.9920000000000004" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Allocated storage">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Allocated storage</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Earlier writer</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">128.68 MB</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="97.22488888888888" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">With raw fallback</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">357.45 MB</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="270.0733333333333" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
</svg>
</div>
<figcaption>Changing a codec and bounding a writer’s memory are separate experiments. Each panel has its own scale.</figcaption>
</figure>

On ten million synthetic quads, the writer bounded additional compression allocations by leaving oversized candidates raw. An independent decoder confirmed the 9,999,998 surviving rows in each of four index orders after two deletions. Allocated storage rose from 128.68 to 357.45 MB. That measurement is for the writer with raw fallback. A newer streaming encoder in Ebo still needs a comparable end-to-end storage test. We haven’t run a matched comparison against commercial databases.

The [new block encoder](https://github.com/lyxsus/ebo/commit/d01ba04d495a639ad97462a7c0dbf3435c090555) writes to a seekable temporary file. It can go back and finish the directory after it knows the encoded block sizes. Tests include truncated input, extra input, failed writes and a file opened for appending. A cap on compression buffers says very little about the resident size of the database process.

## Which version of the program did you use?

Suppose Ebobo replaces a neural operator while I’m looking at yesterday’s result. Reading today’s weights with yesterday’s program and a certificate for a third version would give me a beautifully documented piece of nonsense.

The first version of Ebonest’s skill catalogue stages five things. A graph, a program, weights, a contract and a proof artifact. Each is checked against its expected length and digest. A single transaction checks the parent version and moves the catalogue head. Repeat the current request and you get the same revision. Try to replace a parent somebody else has already advanced and the write fails.

```graph Two writers started at revision 6. One publishes the five references together. The other must reconsider its work against revision 7.
digraph {
 a [label="Revision 6"]; b [label="Writer A\nexpects 6"]; c [label="Writer B\nexpects 6"]; d [label="Revision 7" class="strong"]; e [label="Stale parent\nno publication"]
 a -> b; a -> c; b -> d; c -> e; d -> e [style=dashed label="already current"]
}
```

Checking the bytes of a proof won’t tell you whether the proof establishes the property you care about. Nor does a cursor in a change log let you reconstruct an arbitrary historical database. The skill revision, the reader’s position and the arrangement of files on disk have three different jobs.

We also interrupted 60 writes and storage operations on disposable databases. After each restart we checked the actual facts and the position in the change history. All 60 matched the expected old or new state.

The [parser post’s](blog-ebo-reads-itself.html) 998 out of 999 referred to the tests counted there. In a separate [1,400-case SPARQL suite](https://github.com/w3c/rdf-tests/tree/d50a26826f57e04c356d5c30f47fc03125d2a370/sparql) we have 1,326 exact passes, nine near matches and 65 failures. That’s eight more exact passes than the earlier run of the same 1,400. One apparent regression was our test harness trying to read a graph as a result table. We corrected it and reran that case.

The first eight storage and query checks on our list have passed within their stated workloads. The first query profiles report final row counts, output bytes and time spent serializing results. I’d still like to see the estimates next to the actual number of rows at each join. If the planner predicts five and gets a hundred, I’d like to be able to ask it why.

---

[Ebo research notes](blog-ebo-notes.html) · 2 of 10

[← Can you teach a machine to turn a PDF into a program?](blog-ebo-notes-01-apprentice.html)

[What should a machine keep after it’s solved a problem? →](blog-ebo-notes-03-ebo.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
