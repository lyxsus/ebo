---
title: When I sort the table, where does my selection go?
date: 2026-12-27
summary: How Eboscope represents a value, its places on screen and the events that change it. What happens to a late answer or a missing revision?
---

Select the first row. Sort by value. Are you still looking at the same thing?

<figure class="plot" id="binding">
<div class="research-panels">
<svg viewBox="0 0 284 158" width="284" height="158" role="img" aria-label="Before sorting">
<text x="7" y="19" font-size="16" font-weight="500" fill="var(--muted)" text-anchor="start">Sorted by name</text>
<rect x="4" y="34" width="275" height="34" rx="5" fill="var(--series-1)" opacity="0.15"/>
<text x="15" y="56" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">A</text>
<rect x="47" y="46" width="132" height="10" rx="5" fill="var(--series-1)" opacity="1"/>
<text x="206" y="56" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">12</text>
<text x="214" y="56" font-size="13" font-weight="500" fill="var(--series-1)" text-anchor="start">selected</text>
<rect x="4" y="74" width="275" height="34" rx="5" fill="var(--series-3)" opacity="0.04"/>
<text x="15" y="96" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">B</text>
<rect x="47" y="86" width="44" height="10" rx="5" fill="var(--muted)" opacity="1"/>
<text x="206" y="96" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">4</text>
<rect x="4" y="114" width="275" height="34" rx="5" fill="var(--series-3)" opacity="0.04"/>
<text x="15" y="136" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">C</text>
<rect x="47" y="126" width="88" height="10" rx="5" fill="var(--muted)" opacity="1"/>
<text x="206" y="136" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">8</text>
</svg>
<svg viewBox="0 0 284 158" width="284" height="158" role="img" aria-label="After sorting by value">
<text x="7" y="19" font-size="16" font-weight="500" fill="var(--muted)" text-anchor="start">Sorted by value</text>
<rect x="4" y="34" width="275" height="34" rx="5" fill="var(--series-3)" opacity="0.04"/>
<text x="15" y="56" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">B</text>
<rect x="47" y="46" width="44" height="10" rx="5" fill="var(--muted)" opacity="1"/>
<text x="206" y="56" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">4</text>
<rect x="4" y="74" width="275" height="34" rx="5" fill="var(--series-3)" opacity="0.04"/>
<text x="15" y="96" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">C</text>
<rect x="47" y="86" width="88" height="10" rx="5" fill="var(--muted)" opacity="1"/>
<text x="206" y="96" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">8</text>
<rect x="4" y="114" width="275" height="34" rx="5" fill="var(--series-1)" opacity="0.15"/>
<text x="15" y="136" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">A</text>
<rect x="47" y="126" width="132" height="10" rx="5" fill="var(--series-1)" opacity="1"/>
<text x="206" y="136" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">12</text>
<text x="214" y="136" font-size="13" font-weight="500" fill="var(--series-1)" text-anchor="start">selected</text>
</svg>
</div>
<figcaption>A synthetic view of occurrence identity. The selected item is A. Its row number changes. This illustrates the contract, independently of a renderer.</figcaption>
</figure>

In one sense the answer is very simple. Store the name of the record instead of the row number.

Now display the same record in a chart, a table and a side panel. Put it in the table twice, once under each of two hypotheses. I click the second occurrence. Which one gets the focus?

## One resource, several places

Imagine we’ve recorded a few hundred games of tic-tac-toe. Correct one loss to a draw. The point on the chart should move. So should the number in the table. If you’ve selected the game responsible, you should stay on that game.

How many draw counts do we have? One. How many places are we displaying it? At least two. That’s the same distinction you need to represent the two uses of `x` in `x * x`.

That’s why I want **Eboscope** to treat an interface as a live projection of a graph. “Compare the players” calls for aligned scales. “Find the games that got worse” calls for a selection you can follow into the boards. Same observations, different questions.

In the proposed design, a graph describes the task and another describes possible interactions. The *gestalt* is what you’ll perceive as belonging together. Put the before and after boards side by side, orient them alike and keep the same squares aligned. A design system supplies components, spacing, contrast and keyboard behaviour. A renderer can project those decisions into HTML, SVG or another medium.

When a fact changes, we want to recompute only what depends on it and reconcile those occurrences with the ones already on the screen. A click travels the other way as an event expressing what you want to do. There’s no reason to consult a language model because a score changed.

We’ve implemented a first version of that identity in Ebo. The key is the pair of presentation scope and logical key. The order can change. So can a link to a newer piece of evidence. The identity can survive both. The test fixture covered 48 occurrences and 195 records describing semantic roles, three ways to rebind them and eight cases that had to be refused. These tests exercised the bindings before rendering.

## What did we miss while we were disconnected?

Take a program that subscribes to a stream of changes. Pause the subscriber. Change A to B. Change B back to A. Resume.

What changed? If you compare the two snapshots, absolutely nothing. If B contradicted a source that somebody was relying on, you’ve just lost the most interesting event of the day.

<figure class="plot" id="revision">
<div class="research-panels">
<svg viewBox="0 0 284 136" width="284" height="136" role="img" aria-label="Matching endpoints">
<text x="142" y="18" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Compare snapshots</text>
<path d="M32 67L252 67" stroke="var(--line)" stroke-width="2" stroke-linecap="round"/>
<circle cx="32" cy="67" r="20" stroke="var(--series-3)" fill="var(--paper)" stroke-width="2"/>
<text x="32" y="73" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="32" y="110" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Before</text>
<text x="142" y="60" font-size="18" font-weight="650" fill="var(--muted)" text-anchor="middle">?</text>
<circle cx="252" cy="67" r="20" stroke="var(--series-3)" fill="var(--paper)" stroke-width="2"/>
<text x="252" y="73" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="252" y="110" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Back</text>
</svg>
<svg viewBox="0 0 284 136" width="284" height="136" role="img" aria-label="Two changes replayed">
<text x="142" y="18" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Replay the journal</text>
<path d="M32 67L252 67" stroke="var(--line)" stroke-width="2" stroke-linecap="round"/>
<circle cx="32" cy="67" r="20" stroke="var(--series-3)" fill="var(--paper)" stroke-width="2"/>
<text x="32" y="73" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="32" y="110" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Before</text>
<circle cx="142" cy="67" r="20" stroke="var(--series-2)" fill="var(--paper)" stroke-width="2"/>
<text x="142" y="73" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">B</text>
<text x="142" y="110" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Away</text>
<circle cx="252" cy="67" r="20" stroke="var(--series-3)" fill="var(--paper)" stroke-width="2"/>
<text x="252" y="73" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="252" y="110" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Back</text>
</svg>
</div>
<figcaption>The fact at the end is the fact at the start. Only an ordered history records the contradiction and its withdrawal.</figcaption>
</figure>

We ran this locally with synthetic facts, a live database writer and an open browser. Ebonest kept both revisions. Ebo’s [dependency scheduler](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/research/incremental) ran the affected parts of Ebobo’s calculation. Eboscope showed the intermediate change. Over six commits we needed six derived evaluations where rebuilding each time would have taken twelve, excluding initialization and recovery. Twice the evidence changed while the conclusion stayed the same. A duplicate delivery changed no cards. When compaction removed unread history, the subscriber had to take a new snapshot.

That last case matters just as much when asking two sources a question. In our federation tests a completed query with no matches and a failed request could both leave us with no new facts. Only the first justified an empty answer.

A useful event needs its own identity. I might have received it twice. Or the source might have changed twice, returning to its previous value. I’d like the display to ignore the first sort of repetition and explain the second.

### What works today?

Today an Ebo program can take a typed question and a set of RDF records and compose alternatives from tables, charts, relationships, filters and source bindings. A decoder checks the plan. A browser renders it. When a chart leaves out a required field, the plan can include a table alongside it.

We measured five held tasks. All the designs completed them. Counting clicks, searches, records scanned and scrolling under a fixed formula, record cards cost 43.85 units. Choosing from development feedback cost 15.20. A competent deterministic rule also cost 15.20. I’d keep the simple rule in every subsequent comparison. These are scripted costs. We haven’t measured how people feel about using the designs.

<figure class="plot" id="narrow">
<div class="research-panels">
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Cost in scripted units">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Cost in scripted units</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Individual record cards</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">43.85</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="265.0488888888889" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Development feedback</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">15.20</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="91.87555555555555" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Deterministic rule</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">15.20</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="91.87555555555555" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Late response discarded">
<text x="8" y="18" font-size="16" font-weight="500" fill="var(--ink)" text-anchor="start">Two edits, out of order</text>
<circle cx="20" cy="50" r="5" stroke="var(--series-2)" fill="var(--series-2)" stroke-width="2"/>
<text x="40" y="55" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">Send edit A</text>
<circle cx="20" cy="82" r="5" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
<text x="40" y="87" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">Send edit B</text>
<circle cx="20" cy="114" r="5" stroke="var(--series-3)" fill="var(--series-3)" stroke-width="2"/>
<text x="40" y="119" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">B returns  →  display B</text>
<circle cx="20" cy="146" r="5" stroke="var(--series-2)" fill="var(--series-2)" stroke-width="2"/>
<text x="40" y="151" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">A returns  →  keep B</text>
</svg>
</div>
<figcaption>Scripted interaction costs across five held tasks. All three strategies finished. The deterministic rule tied the choice based on development feedback.</figcaption>
</figure>

There’s a temptation to finish the story at the point where the answer is right. Now edit an input while the previous request is still running. Its answer arrives last. Which number do you see?

In a calculator, built from two equations in a [USGS document](https://pubs.usgs.gov/sir/2010/5212/pdf/sir2010-5212.pdf#page=12), Eboscope generated an interface graph with three inputs and two results. A supplied interpreter rendered it. Each edit called the pinned Ebo program locally. The browser checked that the response belonged to the current edit. A late reply couldn’t replace a newer one. Eleven browser checks covered the interaction, with separate refusal checks for wrong units and invalid input.

We’ve also tried [incremental subscriptions](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/docs/reactive.md) and targeted updates in the browser. The general system I described above is still a design.

Here’s what failure looks like on a calculator for an optical sampling ratio. Type a valid denominator. Now replace it with zero. The calculation has to refuse. What should happen to the earlier result? In the browser checks the previous answer and its evidence both disappeared. Leaving them visible next to the new inputs would make the page assert something the program had explicitly refused to say.

### Can Ebobo learn to make a better interface?

Suppose a proposed design saves me two clicks by hiding the source of the calculation. Does the task still count as completed?

```graph Proposed design. Each visible value depends on source facts and a task. User actions send an intent back. A proposed edit still needs independent checks.
digraph {
  facts [label="Source facts"]
  goal [label="User intent"]
  layout [label="Interactions and visual groups"]
  ui [label="Visible elements" class="strong"]
  critic [label="Proposed edit"]
  tests [label="Independent checks"]
  {rank=same; facts; goal}
  facts -> layout
  goal -> layout
  layout -> ui [class="strong"]
  ui -> goal [label="action"]
  ui -> critic [style=dashed]
  critic -> tests [style=dashed]
  tests -> layout [label="if accepted" style=dashed]
}
```

I’d give a critic two renderings of the same task. Let it propose a local change. Run the interaction again. Is A still selected? Does the late answer stay out of the result? Can I reach the evidence from the keyboard? Does it refer to the right revision?

Keep the edit, the preference, the independent measurements and the failures together. Now we have the beginnings of training data for a smaller critic and for the program that proposes the next interface. We haven’t qualified that loop yet. The interesting part for me is that it’s the same problem as learning which move to try in a warehouse.

---

[Ebo research notes](blog-ebo-notes.html) · 8 of 10

[← When is it cheaper to find out twice?](blog-ebo-notes-07-ebonet.html)

[The calculator was off by 180 degrees →](blog-ebo-notes-09-sources.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
