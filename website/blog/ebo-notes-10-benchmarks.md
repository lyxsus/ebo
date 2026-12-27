---
title: We predicted the next picture. Can we solve the puzzle?
date: 2026-12-27
summary: How to tell an observation from a solution, a training example from a record and a passed benchmark from a useful skill.
---

I give you a picture, let you press one of four buttons and ask you to predict what the next picture will look like. You do that almost perfectly. How good are you at the game?

I don’t know. I haven’t told you what the game is.

In one experiment we gave a small neural operator a Gomoku position and an action. Its job was to predict 32 local spatial relations after that action. All 32 had to agree with the reference for the example to count. On a synthetic panel of 128 held snapshots, the eight-parameter operator went from zero exact vectors to 127 after 96 updates, then 128 after another 96. We supplied the representation, the action and the target definition. Ask this operator where to play and you have called the wrong function.

What if we don’t give it a board? In six new synthetic worlds we supplied a bounded search over possible image alignments and allowed calibration moves in each. Learning about obstacles took exact image predictions from 213 to 232 out of 232. The investigator identified the goal in only five worlds.

## What can you learn from the bits that move?

In a different PushWorld experiment we kept the colours and replaced the action names with opaque identifiers. When an object moves, the area it vacates tells you something about the background. When two patches move together, perhaps they’re parts of one object. Or perhaps one pushed the other.

```graph Same displacement, two possible explanations. A later observation in which only one patch moves can rule out a rigid object. This is a teaching example.
digraph {
 a [label="Two patches move east"]; b [label="One rigid object"]; c [label="Two touching objects"]; d [label="One moves alone" class="strong"]; e [label="Rigid model fails"]
 a -> b; a -> c; b -> d [style=dashed]; c -> d; d -> e
}
```

We supplied a search over ways to lay a grid on an image, follow colours and propagate contact. Four candidate programs agreed with the training observations. On twelve other worlds, the system predicted the colours at the centres of the tiles correctly for 1,151 of 1,152 actions. On the other action it declined to choose. For 96 of those correct pictures we still couldn’t verify a complete decomposition into objects.

In other words, I can show you a correct picture and give you a wrong account of what’s in it.

<figure class="plot" id="lost">
<div class="research-panels">
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Visible states predicted">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Visible states predicted</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">No change</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">76</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="17.944444444444443" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Local lookup</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">596</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="140.72222222222223" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Structured prediction</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">1,151</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="271.7638888888889" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="FrozenLake layouts solved">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">FrozenLake layouts solved</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">4 × 4</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">12</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">6 × 6</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">7</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="158.66666666666666" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">8 × 8</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">1</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="22.666666666666668" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
</svg>
</div>
<figcaption>Two independent tests. On the left the denominator is 1,152 attempted actions. On the right it is twelve reachable layouts of each size. The planner on the right is a host control.</figcaption>
</figure>

In the separate FrozenLake test we measured a planner using earlier observations. It solved 20 of 36 reachable layouts. Remembering only the last observation sequence solved 19. With no memory it solved three. The larger boards also had more holes, so we couldn’t attribute the drop to size alone. These were host planning controls. There’s no trained policy to credit for the 20.

## A perfect speech score

Two local speech recognizers, TinyASR and a quantized Whisper Tiny, each got every normalized word right in our bilingual test. Before you get too excited, there were 26 words. One English clip and two short Russian phrases.

What had we actually checked? We could send a typed request, run a local recognizer and validate the response. The speech inference happened in external programs. Ebo handled the request and the checks. I’d want quite a few more voices before I chose a recognizer on the basis of this test.

## If I give you the grammar, how far can you get?

On 48 questions from four familiar BIG-Bench Hard task families two symbolic implementations got 48 right. Ebo matched them with parsing supplied by the host. Two complete symbolic solvers also got 40 out of 40 on a Hard RuleTaker sample. A more restrictive procedure produced four correct answers and declined 36.

On ten public ARC-AGI-2 training tasks our small search grammar found no fit in eight and ran out of time on two. Eleven target grids, no answers. These are experiments on different tasks with different assumptions. I don’t particularly want to know their average.

## Who chooses the next experiment?

We gave a research program five gaps in the evidence and 23 possible investigations, linked by 56 relationships in an RDF graph. It could check what had already been tried and distinguish a failed prediction from a test that never obtained its inputs. It rejected 17 previously covered scopes. All four new proposals still needed review. The most highly ranked action was to estimate the cost of one of them.

That’s a useful answer. If I ask for a new experiment and get a clever new name for yesterday’s experiment, I’m going to have a very busy weekend.

## How many training examples have we got?

The research inventory for Ebobo, the system I’m building, crossed 100,000 verified views of source material. How many new examples did crossing that threshold admit to training? Zero.

A record might tell you which actions were available and which one somebody took. It doesn’t tell you that the action was good. Take four views of the same event, and you can make a very large dataset without experiencing much of anything.

In one review of development material we had 524 actual image transitions, 600 hidden-state episodes, 24 complete candidate compositions and nine separate planning outcomes. Six hundred episodes had just 31 distinct observable signatures. Eighteen of the 24 compositions failed. The partial labels for their components belong to those same attempts. The nine planning outcomes stayed out of fitting.

I want the record to say who could see what, which alternatives were actually tried, what came from a simulator and what was only a prediction. Otherwise the next clever improvement may simply be that we’ve taught the program to read the answers.

---

[Ebo research notes](blog-ebo-notes.html) · 10 of 10

[← The calculator was off by 180 degrees](blog-ebo-notes-09-sources.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
