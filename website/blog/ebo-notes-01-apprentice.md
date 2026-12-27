---
title: Can you teach a machine to turn a PDF into a program?
date: 2026-12-27
summary: How Apprentice learned which words mean greater than, read a damaged fraction and built a calculator from two equations in a paper about wells.
---

What does “107 inches blip” mean?

The last word is invented. That’s rather important. If a machine tells me that “minimum” means “at least”, I have no idea where it got that from.

Here’s everything it knew about *blip* and *zorp*.

<figure class="plot" id="blip">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="blip0" type="radio" name="blip" checked>107 in · blip</label>
<label><input id="blip1" type="radio" name="blip">31 in · zorp</label>
<label><input id="blip2" type="radio" name="blip">Conflicting rules</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="Four training pairs">
<text x="5" y="18" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">Examples the learner saw</text>
<rect x="3" y="29" width="278" height="31" rx="5" fill="var(--series-1)" opacity="0.09"/>
<text x="11" y="50" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">7 in   blip</text>
<text x="266" y="50" font-size="16" font-weight="700" fill="var(--series-1)" text-anchor="end">x ≥ 7</text>
<rect x="3" y="63" width="278" height="31" rx="5" fill="var(--series-1)" opacity="0.09"/>
<text x="11" y="84" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">83 in   blip</text>
<text x="266" y="84" font-size="16" font-weight="700" fill="var(--series-1)" text-anchor="end">x ≥ 83</text>
<rect x="3" y="97" width="278" height="31" rx="5" fill="var(--series-3)" opacity="0.09"/>
<text x="11" y="118" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">12 in   zorp</text>
<text x="266" y="118" font-size="16" font-weight="700" fill="var(--series-3)" text-anchor="end">x ≤ 12</text>
<rect x="3" y="131" width="278" height="31" rx="5" fill="var(--series-3)" opacity="0.09"/>
<text x="11" y="152" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">96 in   zorp</text>
<text x="266" y="152" font-size="16" font-weight="700" fill="var(--series-3)" text-anchor="end">x ≤ 96</text>
</svg>
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="New request">
<text x="142" y="19" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Prediction on a new input</text>
<text x="142" y="60" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">107 in   blip</text>
<text x="142" y="91" font-size="20" font-weight="650" fill="var(--muted)" text-anchor="middle">↓</text>
<text x="142" y="136" font-size="26" font-weight="650" fill="var(--series-1)" text-anchor="middle">x ≥ 107</text>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="Four training pairs">
<text x="5" y="18" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">Examples the learner saw</text>
<rect x="3" y="29" width="278" height="31" rx="5" fill="var(--series-1)" opacity="0.09"/>
<text x="11" y="50" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">7 in   blip</text>
<text x="266" y="50" font-size="16" font-weight="700" fill="var(--series-1)" text-anchor="end">x ≥ 7</text>
<rect x="3" y="63" width="278" height="31" rx="5" fill="var(--series-1)" opacity="0.09"/>
<text x="11" y="84" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">83 in   blip</text>
<text x="266" y="84" font-size="16" font-weight="700" fill="var(--series-1)" text-anchor="end">x ≥ 83</text>
<rect x="3" y="97" width="278" height="31" rx="5" fill="var(--series-3)" opacity="0.09"/>
<text x="11" y="118" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">12 in   zorp</text>
<text x="266" y="118" font-size="16" font-weight="700" fill="var(--series-3)" text-anchor="end">x ≤ 12</text>
<rect x="3" y="131" width="278" height="31" rx="5" fill="var(--series-3)" opacity="0.09"/>
<text x="11" y="152" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">96 in   zorp</text>
<text x="266" y="152" font-size="16" font-weight="700" fill="var(--series-3)" text-anchor="end">x ≤ 96</text>
</svg>
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="New request">
<text x="142" y="19" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Prediction on a new input</text>
<text x="142" y="60" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">31 in   zorp</text>
<text x="142" y="91" font-size="20" font-weight="650" fill="var(--muted)" text-anchor="middle">↓</text>
<text x="142" y="136" font-size="26" font-weight="650" fill="var(--series-2)" text-anchor="middle">x ≤ 31</text>
</svg>
</div>
</div>
<div class="state s2">
<div class="research-panels">
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="Four training pairs">
<text x="5" y="18" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">Examples the learner saw</text>
<rect x="3" y="29" width="278" height="31" rx="5" fill="var(--series-1)" opacity="0.09"/>
<text x="11" y="50" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">7 in   blip</text>
<text x="266" y="50" font-size="16" font-weight="700" fill="var(--series-1)" text-anchor="end">x ≥ 7</text>
<rect x="3" y="63" width="278" height="31" rx="5" fill="var(--series-1)" opacity="0.09"/>
<text x="11" y="84" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">83 in   blip</text>
<text x="266" y="84" font-size="16" font-weight="700" fill="var(--series-1)" text-anchor="end">x ≥ 83</text>
<rect x="3" y="97" width="278" height="31" rx="5" fill="var(--series-3)" opacity="0.09"/>
<text x="11" y="118" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">12 in   zorp</text>
<text x="266" y="118" font-size="16" font-weight="700" fill="var(--series-3)" text-anchor="end">x ≤ 12</text>
<rect x="3" y="131" width="278" height="31" rx="5" fill="var(--series-3)" opacity="0.09"/>
<text x="11" y="152" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">96 in   zorp</text>
<text x="266" y="152" font-size="16" font-weight="700" fill="var(--series-3)" text-anchor="end">x ≤ 96</text>
</svg>
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="New request">
<text x="142" y="19" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Prediction on a new input</text>
<text x="142" y="60" font-size="18" font-weight="650" fill="var(--ink)" text-anchor="middle">Two opposite readings</text>
<text x="142" y="91" font-size="20" font-weight="650" fill="var(--muted)" text-anchor="middle">↓</text>
<text x="142" y="136" font-size="26" font-weight="650" fill="var(--series-3)" text-anchor="middle">Refuse</text>
</svg>
</div>
</div>
<figcaption>Recorded controls with invented words. Switch the input, then introduce two incompatible rules for the same word. All lengths are in inches.</figcaption>
</figure>

We gave **Apprentice**, the part of my experimental learning system Ebobo that works with documents, a way to represent a measurement and three things it could do with measurements. Construct a lower bound, an upper bound or an interval. We showed it examples paired with the result we wanted. It had to work out which words to look for, where to look for them relative to a number, and which operation to apply.

You can learn this little language in a few seconds. It’s also possible to write a beautiful parser for it in advance. I’d prefer to skip that step for every document I give the machine.

## Where did the parser come from?

In an earlier experiment we’d specified the sentence forms ourselves. This time we took 36 reviewed examples from a technical standard. Fifteen contained a calculation we could justify. The other 21 mattered just as much. If a rule confidently compiles a sentence that only makes sense in the context of an exception on the previous page, I’d prefer a slightly less productive compiler.

The learner took one or two words near a measurement and tried attaching different little programs to them. A word one place after the number might mean “use this as a lower bound”. For two quantities it could also try changing the order. We gave it three positions on either side to search.

```graph From examples to a parser. Several proposals can generate the same rule. A rule needed support from at least two source groups.
digraph {
 a [label="846 proposals"]
 b [label="423 agree on their own example"]
 c [label="225 distinct rules"]
 d [label="60 supported rules"]
 e [label="5 rules selected" class="strong"]
 a -> b -> c
 c -> d [label="15 contradicted, 150 too little support"]
 d -> e [label="greedy selection"]
}
```

The five it kept expressed three lower bounds, an upper bound and an interval. On 20 separate calibration examples the frozen grammar recovered 12 of the 14 admissible rules and accepted one it shouldn’t have. This is supervised learning. We supplied the meaning of the examples. The machine constructed a piece of its own parser.

Now give it a [different 59-page document](https://www.access-board.gov/files/prowag/2023-16149.pdf).

Two diagnostic pages were set aside. We had 143 candidate sentences. How many could a second PDF reader uniquely align with the first? Zero.

This is quite a good way to discover that you’re testing your PDF reader.

Apprentice requested another representation. The [official HTML](https://www.access-board.gov/prowag/complete.html) corroborated 88 sentences. Of those, 36 survived the checks on scope. We evaluated 32 of those and 16 excluded cases, with the expected answers recorded before opening the predictions.

| Same source, two ways to count | Earlier grammar | Learned grammar |
| --- | ---: | ---: |
| Correct out of 19 admissible | 4 | 10 |
| Correct out of 12 after excluding repeated sentences | 4 | 5 |
| False admissions in either comparison | 1 | 1 |

So, did it learn? Yes. How much of that travelled to genuinely new wording? One extra correct rule. I’m much more interested in that one than in the six.

We tried learning again from the mistakes. On 104 development rows the new version raised correct admissions from 35 to 38 and eliminated two false ones. It also lost two previously correct cases. On a fresh [map specification](https://pubs.usgs.gov/of/1986/0005/report.pdf) both versions accepted one unsupported sentence and declined six. On 30 valid constructed cases the revised grammar fell from 20 correct to ten. We kept the earlier version.

## Three PDF readers make the same mistake

Open [page 47 of NASA’s optical guidelines](https://science.nasa.gov/wp-content/uploads/2026/05/joint-optical-guidelines-jul2025-signed.pdf#page=47). Look at the fractions. MuPDF, PDFium and pypdf all returned strings of Gs for the two operands.

<figure class="plot" id="optics">
<div class="research-panels">
<svg viewBox="0 0 284 160" width="284" height="160" role="img" aria-label="EXTRACTED TEXT GGG… over GGG…">
<text x="142" y="17" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">EXTRACTED TEXT</text>
<rect x="4" y="29" width="276" height="99" rx="5" fill="var(--series-2)" opacity="0.07"/>
<text x="142" y="67" font-size="28" font-weight="650" fill="var(--series-2)" text-anchor="middle">GGG…</text>
<path d="M86 79L198 79" stroke="var(--ink)" stroke-width="2" stroke-linecap="round"/>
<text x="142" y="111" font-size="28" font-weight="650" fill="var(--series-2)" text-anchor="middle">GGG…</text>
<text x="142" y="151" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="middle">Can’t identify the operands</text>
</svg>
<svg viewBox="0 0 284 160" width="284" height="160" role="img" aria-label="RENDERED SYMBOLS GFOV over GSD">
<text x="142" y="17" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">RENDERED SYMBOLS</text>
<rect x="4" y="29" width="276" height="99" rx="5" fill="var(--series-4)" opacity="0.07"/>
<text x="142" y="67" font-size="28" font-weight="650" fill="var(--series-4)" text-anchor="middle">GFOV</text>
<path d="M86 79L198 79" stroke="var(--ink)" stroke-width="2" stroke-linecap="round"/>
<text x="142" y="111" font-size="28" font-weight="650" fill="var(--series-4)" text-anchor="middle">GSD</text>
<text x="142" y="151" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="middle">Two distinct quantities</text>
</svg>
</div>
<figcaption>One page, two kinds of observation. This is a schematic of the extraction error. The number of Gs is illustrative.</figcaption>
</figure>

If we’d voted, the result would have been unanimous.

In this separate experiment we’d supplied a way to locate short fraction bars and the symbols above and below them. The program rejected all four equations and requested another measurement. We rendered eight boxes twice and ran two segmentation modes of the same OCR engine on each. All 32 readings agreed. We had two renderers and one OCR model.

The program matched the initials to the surrounding definitions. Ground field of view divided by ground sampling distance. Now it could construct three exact comparisons.

<figure class="plot" id="bounds">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="bounds0" type="radio" name="bounds" checked>7 / 8</label>
<label><input id="bounds1" type="radio" name="bounds">6 / 8</label>
<label><input id="bounds2" type="radio" name="bounds">8 / 8</label>
<label><input id="bounds3" type="radio" name="bounds">10 / 8</label>
<label><input id="bounds4" type="radio" name="bounds">7 / 0</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Under-sampling">
<text x="142" y="24" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">GFOV / GSD</text>
<path d="M19 81L265 81" stroke="var(--line)" stroke-width="4" stroke-linecap="round"/>
<path d="M80 81L204 81" stroke="var(--series-1)" stroke-width="6" stroke-linecap="round"/>
<circle cx="80" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="80" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">¾</text>
<circle cx="142" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="142" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1</text>
<circle cx="204" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="204" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1¼</text>
<path d="M111 43L111 68" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<circle cx="111" cy="68" r="5" stroke="var(--series-2)" fill="var(--series-2)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Inside the open interval">
<text x="142" y="38" font-size="22" font-weight="650" fill="var(--ink)" text-anchor="middle">Under-sampling</text>
<text x="142" y="70" font-size="16" font-weight="650" fill="var(--series-1)" text-anchor="middle">Inside the open interval</text>
<text x="142" y="109" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Tolerance for ≈ 1 unknown</text>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Under-sampling">
<text x="142" y="24" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">GFOV / GSD</text>
<path d="M19 81L265 81" stroke="var(--line)" stroke-width="4" stroke-linecap="round"/>
<path d="M80 81L204 81" stroke="var(--series-1)" stroke-width="6" stroke-linecap="round"/>
<circle cx="80" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="80" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">¾</text>
<circle cx="142" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="142" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1</text>
<circle cx="204" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="204" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1¼</text>
<path d="M80 43L80 68" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<circle cx="80" cy="68" r="5" stroke="var(--series-2)" fill="var(--series-2)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Outside the open interval">
<text x="142" y="38" font-size="22" font-weight="650" fill="var(--ink)" text-anchor="middle">Under-sampling</text>
<text x="142" y="70" font-size="16" font-weight="650" fill="var(--series-1)" text-anchor="middle">Outside the open interval</text>
<text x="142" y="109" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Tolerance for ≈ 1 unknown</text>
</svg>
</div>
</div>
<div class="state s2">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Neither strict test">
<text x="142" y="24" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">GFOV / GSD</text>
<path d="M19 81L265 81" stroke="var(--line)" stroke-width="4" stroke-linecap="round"/>
<path d="M80 81L204 81" stroke="var(--series-1)" stroke-width="6" stroke-linecap="round"/>
<circle cx="80" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="80" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">¾</text>
<circle cx="142" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="142" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1</text>
<circle cx="204" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="204" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1¼</text>
<path d="M142 43L142 68" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<circle cx="142" cy="68" r="5" stroke="var(--series-2)" fill="var(--series-2)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Inside the open interval">
<text x="142" y="38" font-size="22" font-weight="650" fill="var(--ink)" text-anchor="middle">Neither strict test</text>
<text x="142" y="70" font-size="16" font-weight="650" fill="var(--series-1)" text-anchor="middle">Inside the open interval</text>
<text x="142" y="109" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Tolerance for ≈ 1 unknown</text>
</svg>
</div>
</div>
<div class="state s3">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Over-sampling">
<text x="142" y="24" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">GFOV / GSD</text>
<path d="M19 81L265 81" stroke="var(--line)" stroke-width="4" stroke-linecap="round"/>
<path d="M80 81L204 81" stroke="var(--series-1)" stroke-width="6" stroke-linecap="round"/>
<circle cx="80" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="80" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">¾</text>
<circle cx="142" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="142" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1</text>
<circle cx="204" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="204" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1¼</text>
<path d="M204 43L204 68" stroke="var(--series-2)" stroke-width="3" stroke-linecap="round"/>
<circle cx="204" cy="68" r="5" stroke="var(--series-2)" fill="var(--series-2)" stroke-width="2"/>
</svg>
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Outside the open interval">
<text x="142" y="38" font-size="22" font-weight="650" fill="var(--ink)" text-anchor="middle">Over-sampling</text>
<text x="142" y="70" font-size="16" font-weight="650" fill="var(--series-1)" text-anchor="middle">Outside the open interval</text>
<text x="142" y="109" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">Tolerance for ≈ 1 unknown</text>
</svg>
</div>
</div>
<div class="state s4">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Undefined">
<text x="142" y="24" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">GFOV / GSD</text>
<path d="M19 81L265 81" stroke="var(--line)" stroke-width="4" stroke-linecap="round"/>
<path d="M80 81L204 81" stroke="var(--series-1)" stroke-width="6" stroke-linecap="round"/>
<circle cx="80" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="80" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">¾</text>
<circle cx="142" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="142" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1</text>
<circle cx="204" cy="81" r="5" stroke="var(--series-1)" fill="var(--paper)" stroke-width="2"/>
<text x="204" y="110" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">1¼</text>
<text x="142" y="59" font-size="20" font-weight="650" fill="var(--series-2)" text-anchor="middle">?</text>
</svg>
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Refuse zero denominator">
<text x="142" y="38" font-size="22" font-weight="650" fill="var(--ink)" text-anchor="middle">Undefined</text>
<text x="142" y="70" font-size="16" font-weight="650" fill="var(--series-1)" text-anchor="middle">Refuse zero denominator</text>
<text x="142" y="109" font-size="14" font-weight="650" fill="var(--muted)" text-anchor="middle">No result to display</text>
</svg>
</div>
</div>
<figcaption>Try a pair of lengths in the same unit. The purple segment shows the illustrative interval. The open circles exclude the endpoints. This is a worked example of the acquired rules.</figcaption>
</figure>

At 7/8 you’re below one *and* inside the illustrative interval. At exactly one both strict comparisons are false. The fourth expression says approximately equal. How approximately? The document didn’t supply a tolerance there. Neither did the program.

The code generated in **Ebo**, our graph-native programming language, matched an independent rational calculation on 128 fresh pairs and refused 16 invalid inputs. We supplied the rules for units, numerical range and valid measurements. An independent reference was prepared before inspecting the output. This tests what the expressions say. Optical performance is a different question.

## A paper where the second equation runs first

On [page 12 of a USGS report](https://pubs.usgs.gov/sir/2010/5212/pdf/sir2010-5212.pdf#page=12), the first equation divides pumping rate by drawdown. The second tells you how to get drawdown. Give the program the pumping rate and the two depths. There’s no input box for drawdown.

```graph The paper gives the equations in the opposite order to their execution. The shared symbol s is both a result and an input.
digraph {
 d [label="Depth now\n100 ft"]
 old [label="Initial depth\n97 ft"]
 diff [label="Subtract · equation 2"]
 s [label="Drawdown s\n3 ft" class="strong"]
 q [label="Flow Q\n7 gal/min"]
 div [label="Divide · equation 1"]
 result [label="Specific capacity\n7/3 gal/min per foot" class="strong"]
 d -> diff; old -> diff; diff -> s; s -> div [label="denominator"]; q -> div [label="numerator"]; div -> result
}
```

This time the grammar knew how to wire a subtraction into a division. We chose the paper and supplied geometric grouping, a way to read numbered equations and a way to look for nearby definitions. It had to find the operands, their order, their units and the intermediate quantity. Of 20 candidates it rejected 18. It recovered the two equations and five definitions, wrote 38 RDF statements about them and emitted a typed Ebo program.

<figure class="plot" id="well">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="well0" type="radio" name="well" checked>100 ft</label>
<label><input id="well1" type="radio" name="well">97 ft</label>
<label><input id="well2" type="radio" name="well">96 ft</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Depths in feet, schematic">
<path d="M15 27L269 27" stroke="var(--ink)" stroke-width="2" stroke-linecap="round"/>
<text x="10" y="18" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Ground</text>
<rect x="66" y="28" width="46" height="134" rx="5" fill="var(--line)" opacity="1"/>
<rect x="69" y="92" width="40" height="69" rx="5" fill="var(--series-3)" opacity="0.48"/>
<rect x="155" y="28" width="46" height="134" rx="5" fill="var(--line)" opacity="1"/>
<rect x="158" y="131" width="40" height="30" rx="5" fill="var(--series-3)" opacity="0.48"/>
<path d="M32 92L236 92" stroke="var(--series-3)" stroke-width="1.6" stroke-linecap="round"/>
<text x="10" y="85" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">97 ft</text>
<text x="209" y="124" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">100 ft</text>
<text x="90" y="52" font-size="13" font-weight="650" fill="var(--ink)" text-anchor="middle">Start</text>
<text x="178" y="52" font-size="13" font-weight="650" fill="var(--ink)" text-anchor="middle">Now</text>
</svg>
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Arithmetic or refusal">
<text x="8" y="23" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Drawdown in feet</text>
<text x="8" y="56" font-size="22" font-weight="500" fill="var(--ink)" text-anchor="start">100 − 97 = 3</text>
<text x="8" y="98" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Specific capacity</text>
<text x="8" y="133" font-size="23" font-weight="500" fill="var(--series-4)" text-anchor="start">7 ÷ 3 = 7/3</text>
<text x="8" y="158" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">gallons per minute per foot</text>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Depths in feet, schematic">
<path d="M15 27L269 27" stroke="var(--ink)" stroke-width="2" stroke-linecap="round"/>
<text x="10" y="18" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Ground</text>
<rect x="66" y="28" width="46" height="134" rx="5" fill="var(--line)" opacity="1"/>
<rect x="69" y="92" width="40" height="69" rx="5" fill="var(--series-3)" opacity="0.48"/>
<rect x="155" y="28" width="46" height="134" rx="5" fill="var(--line)" opacity="1"/>
<rect x="158" y="92" width="40" height="69" rx="5" fill="var(--series-3)" opacity="0.48"/>
<path d="M32 92L236 92" stroke="var(--series-3)" stroke-width="1.6" stroke-linecap="round"/>
<text x="10" y="85" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">97 ft</text>
<text x="209" y="85" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">97 ft</text>
<text x="90" y="52" font-size="13" font-weight="650" fill="var(--ink)" text-anchor="middle">Start</text>
<text x="178" y="52" font-size="13" font-weight="650" fill="var(--ink)" text-anchor="middle">Now</text>
</svg>
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Arithmetic or refusal">
<text x="8" y="23" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Drawdown in feet</text>
<text x="8" y="56" font-size="22" font-weight="500" fill="var(--ink)" text-anchor="start">97 − 97 = 0</text>
<text x="8" y="98" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Specific capacity</text>
<text x="8" y="133" font-size="23" font-weight="500" fill="var(--series-2)" text-anchor="start">Refuse</text>
<text x="8" y="158" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Drawdown must be positive</text>
</svg>
</div>
</div>
<div class="state s2">
<div class="research-panels">
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Depths in feet, schematic">
<path d="M15 27L269 27" stroke="var(--ink)" stroke-width="2" stroke-linecap="round"/>
<text x="10" y="18" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Ground</text>
<rect x="66" y="28" width="46" height="134" rx="5" fill="var(--line)" opacity="1"/>
<rect x="69" y="92" width="40" height="69" rx="5" fill="var(--series-3)" opacity="0.48"/>
<rect x="155" y="28" width="46" height="134" rx="5" fill="var(--line)" opacity="1"/>
<rect x="158" y="79" width="40" height="82" rx="5" fill="var(--series-3)" opacity="0.48"/>
<path d="M32 92L236 92" stroke="var(--series-3)" stroke-width="1.6" stroke-linecap="round"/>
<text x="10" y="85" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">97 ft</text>
<text x="209" y="72" font-size="15" font-weight="500" fill="var(--ink)" text-anchor="start">96 ft</text>
<text x="90" y="52" font-size="13" font-weight="650" fill="var(--ink)" text-anchor="middle">Start</text>
<text x="178" y="52" font-size="13" font-weight="650" fill="var(--ink)" text-anchor="middle">Now</text>
</svg>
<svg viewBox="0 0 284 170" width="284" height="170" role="img" aria-label="Arithmetic or refusal">
<text x="8" y="23" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Drawdown in feet</text>
<text x="8" y="56" font-size="22" font-weight="500" fill="var(--ink)" text-anchor="start">96 − 97 = -1</text>
<text x="8" y="98" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Specific capacity</text>
<text x="8" y="133" font-size="23" font-weight="500" fill="var(--series-2)" text-anchor="start">Refuse</text>
<text x="8" y="158" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Drawdown must be positive</text>
</svg>
</div>
</div>
<figcaption>Three recorded test inputs. Set the depth during pumping. The initial depth stays at 97 feet and the rate at seven gallons a minute. The depth scale is schematic.</figcaption>
</figure>

On 62 numerical tests the program returned the expected exact fractions. It refused eight malformed or unsupported requests. Asking for a table on another page exposed a different problem. The grid reader failed. Using word baselines and gaps instead produced 41 rows, 40 of which we could corroborate.

**Eboscope** took the calculator description and constructed an interface with three inputs and two results. In the browser test each edit invoked the generated Ebo program locally. Eleven checks covered answers and refusals. The little illustration here lets you replay three cases offline.

Learning a grammar, choosing another observation and generating code are three different accomplishments. I’d like to know which one a machine has managed before I tell it to go and read another 17,000 pages.

## What survived when we took the paper away?

Take 300 kelvin and convert it to degrees Celsius. Now take a *rise* of 300 kelvin and do the same thing. If your function has just subtracted 273.15 twice, you see the problem with a type called `Number`.

The first answer is 26.85 °C. The second is a rise of 300 °C.

<figure class="plot" id="degrees">
<div class="research-panels">
<svg viewBox="0 0 284 174" width="284" height="174" role="img" aria-label="READING">
<text x="8" y="19" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">READING</text>
<rect x="5" y="34" width="274" height="51" rx="5" fill="var(--series-4)" opacity="0.09"/>
<text x="142" y="67" font-size="23" font-weight="650" fill="var(--series-4)" text-anchor="middle">300 K</text>
<text x="142" y="112" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">300 − 273.15 = 26.85 °C</text>
<text x="142" y="150" font-size="17" font-weight="650" fill="var(--series-4)" text-anchor="middle">26.85 × 1.8 + 32 = 80.33 °F</text>
</svg>
<svg viewBox="0 0 284 174" width="284" height="174" role="img" aria-label="CHANGE">
<text x="8" y="19" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">CHANGE</text>
<rect x="5" y="34" width="274" height="51" rx="5" fill="var(--series-2)" opacity="0.09"/>
<text x="142" y="67" font-size="23" font-weight="650" fill="var(--series-2)" text-anchor="middle">+300 K</text>
<text x="142" y="112" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">+300 °C</text>
<text x="142" y="150" font-size="17" font-weight="650" fill="var(--series-2)" text-anchor="middle">300 × 1.8 = 540 °F change</text>
</svg>
</div>
<figcaption>Same number, same unit, different operation. The second column shows the arithmetic for comparison. The acquired program declines temperature differences.</figcaption>
</figure>

The investigator found a unit equation in the [BIPM SI Brochure](https://www.bipm.org/documents/20126/41483022/SI-Brochure-9-EN.pdf/2d2b50bf-f2b4-9661-f402-5f9d66e4b507?version=7.0#page=19) and asked for the surrounding definitions on page 19. It acquired an exact rational conversion for absolute readings. Intervals and unspecified kinds were refused. We supplied the symbolic grammar, the clues for recognizing scope and the compiler. The equation supplied the offset.

There were 137 candidate formula lines. The equation alone didn’t settle what kind of quantity we had. A request for the context on page 19 returned 23 text blocks and another extraction of the page. Only then did Apprentice have evidence for both the offset and the distinction between a reading and a difference.

A fresh process then received a different source, the [National Weather Service entry for Fahrenheit](https://marine.weather.gov/glossary.php?word=fahrenheit), and a request to convert kelvin to Fahrenheit. The new source supplied the Celsius-to-Fahrenheit part. With the earlier skill absent, the system declined all 78 valid inputs. With it available, the system retrieved the program from Ebonest, our database. It checked the evidence and connected the two operations.

All 78 results were exact. Six were deliberate boundary repeats from the earlier panel. Both versions refused all eight invalid inputs. A reference given the formula also got all 78 right.

Then we found two perfectly legal inputs to the first operation whose exact intermediate fractions were too large for the second. Both compositions refused. We had specified what the numbers meant and neglected to say enough about how big they could get.

So I’d like the ports to say something about ranges and precision too. Ideally we should catch that incompatibility when we wire the graph, before somebody types in the number.

This is the sort of test I want for every claim of reuse. Take the earlier skill away. Leave the second source, the goal and the arithmetic alone. What stops working?

The next experiment I want is slightly nastier. Give it a second edition of the paper. Change one definition. Ask it which calculators it would withdraw, and why.

---

[Ebo research notes](blog-ebo-notes.html) · 1 of 10

[Why did the database make 960,000 pairs? →](blog-ebo-notes-02-ebonest.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
