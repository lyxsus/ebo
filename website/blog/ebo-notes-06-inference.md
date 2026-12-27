---
title: What did the sensor tell you when it said nothing?
date: 2026-12-27
summary: A noisy corridor, a hidden card, two false company matches and the difference between uncertainty and a missing answer.
---

A sensor is somewhere in a corridor with three cells. You have no reason to prefer one cell over another. If it’s in A it beeps one time in ten. In B it beeps three times in ten. In C it beeps six times in ten.

It doesn’t beep. Where is it?

<figure class="plot" id="signal">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="signal0" type="radio" name="signal" checked>Before</label>
<label><input id="signal1" type="radio" name="signal">Beep</label>
<label><input id="signal2" type="radio" name="signal">Silence</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Three locations. Chance of a beep">
<text x="142" y="20" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Chance of a beep here</text>
<rect x="4" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.10166666666666666"/>
<text x="48" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="48" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">10%</text>
<rect x="97" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.185"/>
<text x="141" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">B</text>
<text x="141" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">30%</text>
<rect x="190" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.31"/>
<text x="234" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">C</text>
<text x="234" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">60%</text>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Chance of being here">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Chance of being here</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell A</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">⅓</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="90.66666666666666" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell B</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">⅓</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="90.66666666666666" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell C</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">⅓</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="90.66666666666666" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Three locations. Chance of a beep">
<text x="142" y="20" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Chance of a beep here</text>
<rect x="4" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.10166666666666666"/>
<text x="48" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="48" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">10%</text>
<rect x="97" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.185"/>
<text x="141" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">B</text>
<text x="141" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">30%</text>
<rect x="190" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.31"/>
<text x="234" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">C</text>
<text x="234" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">60%</text>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Chance of being here">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Chance of being here</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell A</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">10%</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="27.200000000000003" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell B</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">30%</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="81.6" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell C</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">60%</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="163.2" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
</div>
</div>
<div class="state s2">
<div class="research-panels">
<svg viewBox="0 0 284 141" width="284" height="141" role="img" aria-label="Three locations. Chance of a beep">
<text x="142" y="20" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">Chance of a beep here</text>
<rect x="4" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.10166666666666666"/>
<text x="48" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">A</text>
<text x="48" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">10%</text>
<rect x="97" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.185"/>
<text x="141" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">B</text>
<text x="141" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">30%</text>
<rect x="190" y="41" width="88" height="90" rx="5" fill="var(--series-3)" opacity="0.31"/>
<text x="234" y="73" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">C</text>
<text x="234" y="108" font-size="19" font-weight="650" fill="var(--ink)" text-anchor="middle">60%</text>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Chance of being here">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Chance of being here</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell A</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">45%</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="122.4" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell B</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">35%</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="95.19999999999999" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Cell C</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">20%</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="54.400000000000006" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
</div>
</div>
<figcaption>A toy sensor. Choose what you heard. The left panel describes the instrument. The right panel describes your belief about its location.</figcaption>
</figure>

Imagine ten trials in each cell. You’d expect nine silences in A, seven in B and four in C. Nine out of twenty gives A a probability of 45%. A is the best single guess. If you guess A you’ll probably be wrong.

That’s a made-up example. Here’s what happened in an actual offline experiment with Ebobo, the learning system I’m building.

We simulated a noisy sensor moving through a three-cell corridor. With 24 permitted inspections during acquisition, the active version’s hidden-position log loss fell from 1.3332 to 0.8124 on 384 subsequent observations. It abstained 300 times and was confidently wrong ten times. Scheduling inspections in advance did nearly as well. I’d like to claim that choosing what to look at was the clever part. These results won’t let me.

## Known to whom?

We ran an offline simulation of Kuhn poker with three cards. I know my card. I see the other player’s public actions. If we reach a showdown I see their card. If they fold, I don’t. The simulator knows both cards and the rule that determines how often the other player takes each action. Whoever scores the experiment has access to all of that. The investigator has to make do with my view.

Does a bet tell me about the card, or about the player? Decide too early that the player rarely bluffs and every bet looks like a good card.

Ebo kept a probability for each combination of card and behaviour rule. After each action it multiplied those probabilities by the likelihood of that action, then rescaled them to sum to one. At showdown it eliminated incompatible cards. We checked the fixed-point updates independently with exact fractions.

This worked rather well when the other player used one of the three rules in the library. Then we gave the simulator a fourth rule.

If you ask which of three wrong answers is right, Bayes’ rule is quite prepared to help.

### Can it change the question?

We supplied ten ways of sharing probabilities across cards and situations. The program alternated between estimating the missing information and updating the probability tables. On the first sample the gain was too small to justify extra parameters. After 192 additional hands for fitting and a separate validation sample, the same rule admitted an eight-parameter table. Then we froze it.

Here are the next 107 opponent decisions in 96 new hands. The Brier score is the average squared error of a probability for a binary action. Card log loss is the average of minus the natural logarithm of the probability assigned to the actual card. A confident mistake is expensive. Lower is better in both columns.

| What the predictor knew | Action Brier | Card log loss |
| --- | --- | --- |
| Earlier frozen model | 0.2626 | 0.8257 |
| Old family refitted with more data | 0.2636 | 0.8282 |
| Newly selected table | 0.2406 | 0.5836 |
| Full table, diagnostic only | 0.2429 | 0.5528 |
| Actual behaviour rule, card still hidden | 0.2380 | 0.5672 |

More observations inside the old family did very little. Changing the family mattered. The full table actually scored better on the hidden card in this sample. We couldn’t use that score to choose the model without giving the investigator access to the very secrets we had excluded.

At a 90% threshold the selected model declined to name a single card on **all 107 occasions**. It still returned a distribution every time. If you measured progress by counting confident answers, you’d have missed the whole result.

## What if the right answer never made it onto the list?

We searched [France’s business register](https://www.data.gouv.fr/dataservices/api-recherche-dentreprises) by name for 84 companies from [GLEIF](https://www.gleif.org/en/about/open-data). A separate identifier lookup supplied the answers. The matcher saw just names, towns, postcodes and opaque labels.

On 28 development queries it searched 336 rules, penalizing false links most heavily. It rejected 84 unsafe candidates and chose a gratifyingly dull rule. Require an exact name, agreement on either town or postcode, and a unique match.

<figure class="plot" id="locality">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="locality0" type="radio" name="locality" checked>Names only</label>
<label><input id="locality1" type="radio" name="locality">Ask for locality</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="Recorded collision sizes, illustrative candidate order">
<text x="6" y="19" font-size="16" font-weight="500" fill="var(--ink)" text-anchor="start">Exact name matches</text>
<text x="5" y="58" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">01</text>
<circle cx="54" cy="53" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="92" cy="53" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="130" cy="53" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="168" cy="53" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="206" cy="53" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<text x="275" y="58" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">5 left</text>
<text x="5" y="103" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">02</text>
<circle cx="54" cy="98" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="92" cy="98" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="130" cy="98" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<text x="275" y="103" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">3 left</text>
<text x="5" y="148" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">03</text>
<circle cx="54" cy="143" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<circle cx="92" cy="143" r="12" stroke="var(--series-1)" fill="var(--series-1)" stroke-width="2"/>
<text x="275" y="148" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">2 left</text>
</svg>
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Correct links out of 84">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Correct links out of 84</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Unique name</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">66</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="213.71428571428572" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Require locality too</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">76</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="246.0952380952381" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 166" width="284" height="166" role="img" aria-label="Recorded collision sizes, illustrative candidate order">
<text x="6" y="19" font-size="16" font-weight="500" fill="var(--ink)" text-anchor="start">Exact name matches</text>
<text x="5" y="58" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">01</text>
<circle cx="54" cy="53" r="12" stroke="var(--series-4)" fill="var(--series-4)" stroke-width="2"/>
<circle cx="92" cy="53" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<circle cx="130" cy="53" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<circle cx="168" cy="53" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<circle cx="206" cy="53" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<text x="275" y="58" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">1 left</text>
<text x="5" y="103" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">02</text>
<circle cx="54" cy="98" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<circle cx="92" cy="98" r="12" stroke="var(--series-4)" fill="var(--series-4)" stroke-width="2"/>
<circle cx="130" cy="98" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<text x="275" y="103" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">1 left</text>
<text x="5" y="148" font-size="15" font-weight="500" fill="var(--muted)" text-anchor="start">03</text>
<circle cx="54" cy="143" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<circle cx="92" cy="143" r="12" stroke="var(--line)" fill="none" stroke-width="2"/>
<text x="275" y="148" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">1 left</text>
</svg>
<svg viewBox="0 0 284 135" width="284" height="135" role="img" aria-label="Correct links out of 84">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Correct links out of 84</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Unique name</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">66</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="213.71428571428572" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Require locality too</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">76</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="246.0952380952381" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
</div>
</div>
<figcaption>Three real collisions, shown with anonymous dots in arbitrary order. The totals on the right include the development set.</figcaption>
</figure>

On the next 28 queries it made 23 correct links and left five open. After we reopened the registry and retrieved the rule unchanged, it made 27 correct links on a third group of 28 and left one open. Across all three groups, including development, the unique-name baseline had 66 correct links, two false links and 16 deferrals. The selected rule had 76 correct, zero false and eight deferrals.

Why eight? Because the right company wasn’t in the returned candidates in any of those eight cases. How much would a better ranking function help? Exactly zero.

In three recorded name collisions the investigator asked for locality. Five candidates became one, three became one, two became one. The independent identifiers confirmed all three. “One candidate left in this response” and “only one such company exists” require very different evidence.

One problem needs a better probability distribution. One needs a bigger family of hypotheses. One needs a different query. “Low confidence” is a remarkably unhelpful instruction if what you want to know is what to do next.

---

[Ebo research notes](blog-ebo-notes.html) · 6 of 10

[← Why walk nine steps to push a box once?](blog-ebo-notes-05-composition.html)

[When is it cheaper to find out twice? →](blog-ebo-notes-07-ebonet.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
