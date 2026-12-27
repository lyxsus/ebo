---
title: The calculator was off by 180 degrees
date: 2026-12-27
summary: Reading a solar equation, following its dependencies, inspecting a table and deciding exactly which part of an answer to withdraw.
---

At 45° north at solar noon on the equinox, which way does a vertical pole cast its shadow? Which way is the sun?

One reading of a printed expression put the sun due north.

<figure class="plot" id="bearing">
<div class="research-panels">
<svg viewBox="0 0 284 190" width="284" height="190" role="img" aria-label="Due north">
<circle cx="142" cy="86" r="55" stroke="var(--line)" fill="none" stroke-width="2"/>
<text x="142" y="18" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="middle">N</text>
<text x="142" y="163" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="middle">S</text>
<text x="73" y="91" font-size="13" font-weight="650" fill="var(--muted)" text-anchor="middle">W</text>
<text x="211" y="91" font-size="13" font-weight="650" fill="var(--muted)" text-anchor="middle">E</text>
<path d="M142 86L142 40" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<path d="M142 40L135 52" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<path d="M142 40L149 52" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<circle cx="142" cy="86" r="4" stroke="var(--ink)" fill="var(--ink)" stroke-width="2"/>
<text x="142" y="187" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Literal expression  ·  0°</text>
</svg>
<svg viewBox="0 0 284 190" width="284" height="190" role="img" aria-label="Due south">
<circle cx="142" cy="86" r="55" stroke="var(--line)" fill="none" stroke-width="2"/>
<text x="142" y="18" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="middle">N</text>
<text x="142" y="163" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="middle">S</text>
<text x="73" y="91" font-size="13" font-weight="650" fill="var(--muted)" text-anchor="middle">W</text>
<text x="211" y="91" font-size="13" font-weight="650" fill="var(--muted)" text-anchor="middle">E</text>
<path d="M142 86L142 132" stroke="var(--series-4)" stroke-width="3" stroke-linecap="round"/>
<path d="M142 132L135 120" stroke="var(--series-4)" stroke-width="3" stroke-linecap="round"/>
<path d="M142 132L149 120" stroke="var(--series-4)" stroke-width="3" stroke-linecap="round"/>
<circle cx="142" cy="86" r="4" stroke="var(--ink)" fill="var(--ink)" stroke-width="2"/>
<text x="142" y="187" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Vector check  ·  180°</text>
</svg>
</div>
<figcaption>Observer at 45° north. Declination and hour angle both zero. Both bearings are measured clockwise from north.</figcaption>
</figure>

## Where did the bearing come from?

Open NOAA’s two-page [General Solar Position Calculations](https://www.gml.noaa.gov/grad/solcalc/solareqns.PDF). A human reading a fraction uses the length of the bar to decide what belongs underneath. A stream of extracted text can give you every character and lose that one rather consequential fact.

In Apprentice, the part of Ebobo that turns documents into executable operations, we supplied 32 possible interpretations and a bounded grammar for arithmetic. The investigator chose five regions to inspect. The alternatives went from 32 to 16 to 8 to 4 to 2 to 1. Geometry resolved two fractions. Text settled the leap-year denominator and sign conventions.

One interpretation left. Are we done?

The zenith equation contains `cost(lat)`. I have a pretty good idea what the author intended. Do I want a calculator that silently edits its sources whenever it has a pretty good idea?

The program compiled seven equations, withholding zenith and the dependent azimuth. Across 36 fresh inputs all 252 values matched an independent transcription within 10⁻⁸. Six invalid inputs were refused.

A native search procedure turned the unresolved quantities into two search requests. One selected source was inaccessible. An independently printed equation on [page 4 of Sandia’s technical reference](https://www.sandia.gov/app/uploads/sites/167/2022/03/SGHAT_Technical_Reference-v6.pdf#page=4) let us compare two proposed readings, sine and cosine. Only cosine agreed after matching the variables and rearranging the expressions.

A separate layer used the previous calculator unchanged. On 36 new cases it supplied 72 additional angle values, checked against an independent vector calculation. All 252 earlier output strings survived.

Azimuth still had a problem. Put the observer at 45° north, set declination and hour angle to zero, and ask for the bearing clockwise from north. The literal expression gave 0°. The vector calculation gave 180°. This is a fairly large discrepancy if you’re deciding which way to face.

A later amendment used the convention in [Reda and Andreas, page 17](https://docs.nlr.gov/docs/fy08osti/34302.pdf#page=17). We checked it against vector geometry on 36 fresh cases and refused four direct cases where the bearing was undefined. That doesn’t improve the underlying approximate solar model. It does let us say exactly which reading of which source produced the bearing.

```graph A correction can depend on more than one paper. The original seven results remain available. The bearing has a separate convention and can still be undefined.
digraph {
 a [label="NOAA\nSeven equations"]; b [label="Sandia\nCosine witness"]; c [label="Zenith"]; d [label="Bearing convention"]; e [label="Azimuth" class="strong"]; f [label="Independent vector check"]
 a -> c; b -> c; c -> e; d -> e; e -> f [style=dashed]
}
```

## What if the number is in the wrong column?

I can make a table parser that reads every character correctly and still gets the table wrong. Take these two numbers. Which columns does the word “Quarter” cover?

<figure class="plot" id="columns">
<div class="research-panels">
<svg viewBox="0 0 284 164" width="284" height="164" role="img" aria-label="Quarter spans one column">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">One orphaned column</text>
<rect x="8" y="31" width="129" height="33" rx="5" fill="var(--series-2)" opacity="0.16"/>
<text x="72" y="53" font-size="17" font-weight="650" fill="var(--ink)" text-anchor="middle">Quarter</text>
<path d="M72 65L72 92" stroke="var(--series-2)" stroke-width="2" stroke-linecap="round"/>
<rect x="9" y="93" width="126" height="32" rx="5" fill="var(--series-3)" opacity="0.1"/>
<text x="72" y="115" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Q1</text>
<text x="72" y="151" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">12</text>
<path d="M72 65L211 92" stroke="var(--line)" stroke-width="2" stroke-linecap="round"/>
<rect x="148" y="93" width="126" height="32" rx="5" fill="var(--series-3)" opacity="0.1"/>
<text x="211" y="115" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Q2</text>
<text x="211" y="151" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">13</text>
<text x="212" y="54" font-size="20" font-weight="650" fill="var(--series-2)" text-anchor="middle">?</text>
</svg>
<svg viewBox="0 0 284 164" width="284" height="164" role="img" aria-label="Quarter spans two columns">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">One parent for both</text>
<rect x="8" y="31" width="268" height="33" rx="5" fill="var(--series-4)" opacity="0.16"/>
<text x="142" y="53" font-size="17" font-weight="650" fill="var(--ink)" text-anchor="middle">Quarter</text>
<path d="M142 65L72 92" stroke="var(--series-4)" stroke-width="2" stroke-linecap="round"/>
<rect x="9" y="93" width="126" height="32" rx="5" fill="var(--series-3)" opacity="0.1"/>
<text x="72" y="115" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Q1</text>
<text x="72" y="151" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">12</text>
<path d="M142 65L211 92" stroke="var(--series-4)" stroke-width="2" stroke-linecap="round"/>
<rect x="148" y="93" width="126" height="32" rx="5" fill="var(--series-3)" opacity="0.1"/>
<text x="211" y="115" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Q2</text>
<text x="211" y="151" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">13</text>
</svg>
</div>
<figcaption>An invented header. Both readings preserve the text and every number. Only one gives both values the right parent.</figcaption>
</figure>

On 109 FinTabNet tables from 56 issuers outside the fitting set, a frozen ranker chose among candidate graphs representing the table structure. It started with the text regions and their boxes. We were testing the grouping of cells, with OCR already out of the way.

The strongest comparison on individual cells got 2,208 of 2,763 assignments right. The new ranker got 2,287. That’s 79 more. Count whole tables and the best comparison got 43 right. The ranker got 44.

It still made 476 wrong assignments. Even a selector told which available candidate was best could only get 101 tables completely right. On the other eight, the search had already left the right answer out.

## Which page should it ask for next?

A rule started halfway through a sentence in a separate document test. Going back one page recovered a condition and a bound. The scope of an alternative was still ambiguous, so the investigator withheld the complete rule. In a separate check of the machinery for precedence and cross-references, 34 of 83 constructed cases returned a value. The other 49 correctly refused, including cycles and conflicting instructions.

In another experiment we let the system choose among three parsers on previously located table pages. On six evaluation pages it recovered 79 of 146 reference rows, up from 32 with the previous default. Which parser did it choose? The same one on every page. Picking the best fixed parser on the training examples tied it exactly.

We then gave an intake procedure one goal across 72 documents totalling 17,764 pages. It requested OCR for five textless sources. We ended up with corroborating text for 68 documents and four unresolved sources. That gives us observations. It certainly doesn’t give us 72 verified programs.

The next time somebody shows me a calculator extracted from a paper I’m going to ask for the page. Then I’m going to ask for a case where the calculator won’t give me an answer.

---

[Ebo research notes](blog-ebo-notes.html) · 9 of 10

[← When I sort the table, where does my selection go?](blog-ebo-notes-08-eboscope.html)

[We predicted the next picture. Can we solve the puzzle? →](blog-ebo-notes-10-benchmarks.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
