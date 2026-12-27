---
title: It fixed 28 mistakes. Which four did it introduce?
date: 2026-12-27
summary: Handwriting, small neural operators, a player that got worse with more training, and what Ebobo did about it.
---

We changed a digit recognizer in Ebobo, the learning system I’m building, and gave both versions the same 384 previously unused handwritten digits. The first got 209 right. The second got 233 right.

That’s an improvement of 24. Now tell me how many mistakes it fixed.

<figure class="plot" id="digits">
<div class="research-panels">
<svg viewBox="0 0 284 161" width="284" height="161" role="img" aria-label="28 corrected and four lost">
<rect x="19" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="31.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="50" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="62.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="81" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="93.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="112" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="124.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="143" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="155.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="174" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="186.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="205" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="217.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="236" y="10" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="248.5" y="28" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="19" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="31.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="50" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="62.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="81" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="93.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="112" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="124.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="143" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="155.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="174" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="186.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="205" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="217.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="236" y="40" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="248.5" y="58" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="19" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="31.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="50" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="62.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="81" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="93.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="112" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="124.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="143" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="155.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="174" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="186.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="205" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="217.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="236" y="70" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="248.5" y="88" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="19" y="100" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="31.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="50" y="100" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="62.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="81" y="100" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="93.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="112" y="100" width="25" height="24" rx="5" fill="var(--series-4)" opacity="0.9"/>
<text x="124.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">+</text>
<rect x="143" y="100" width="25" height="24" rx="5" fill="var(--series-2)" opacity="0.9"/>
<text x="155.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">−</text>
<rect x="174" y="100" width="25" height="24" rx="5" fill="var(--series-2)" opacity="0.9"/>
<text x="186.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">−</text>
<rect x="205" y="100" width="25" height="24" rx="5" fill="var(--series-2)" opacity="0.9"/>
<text x="217.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">−</text>
<rect x="236" y="100" width="25" height="24" rx="5" fill="var(--series-2)" opacity="0.9"/>
<text x="248.5" y="118" font-size="17" font-weight="650" fill="white" text-anchor="middle">−</text>
<text x="142" y="151" font-size="16" font-weight="650" fill="var(--ink)" text-anchor="middle">28 repaired     •     4 broken</text>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Correct on 384 images">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Correct on 384 images</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Before adaptation</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">209</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="148.04166666666666" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">After adaptation</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">233</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="165.04166666666666" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Raw pixels</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">226</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="160.08333333333334" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
</svg>
</div>
<figcaption>Each square represents one of the 32 predictions that changed correctness. The other 352 kept the same success or failure status.</figcaption>
</figure>

Both versions used the same features, network architecture and inference budget. Training histories differed. A neural network working from raw pixels got 226 right. A prototype classifier got 189. The adapted model gained seven answers over the raw network and 24 over its own earlier version. I care about the second comparison because I want to know what changed when we taught it something.

Requiring the prototype and the network to agree removed 54 errors. It also suppressed 48 correct answers. Whether that’s a good policy rather depends on what you intend to do with the digit.

## How small is the neural part?

In an earlier experiment on the 10,000 MNIST test images we measured block brightness, row and column totals and other properties of the image. We kept thirty representative feature vectors. Those alone took 8,400 bytes. If the closest match was sufficiently convincing, we could skip the neural network.

```graph The gate was fixed on development data. The two routes account for all 10,000 test images.
digraph {
 a [label="10,000 images"]; b [label="Geometry and prototypes"]; c [label="6,156 direct answers"]; d [label="3,844 sent to the network" class="strong"]
 a -> b; b -> c; b -> d
}
```

Averaged over two seeds, the 3,274-parameter network on those features scored 91.41% when run on every image and 90.96% with the gate. Training a bigger network only on the difficult cases gave 90.505% overall. A larger raw-pixel model reached 94.255%. Getting to skip work on six images out of ten is interesting. I still have to count the cost of deciding which six.

In a different test we had a 3,556-byte neural component for tagging words. The dictionary took 1,269,682 bytes as indented JSON and 98,349 bytes compressed. I can make the neural network sound very small by ending the sentence early.

## How Ebobo can tell it got worse

Imagine an unfamiliar board. Press a button and a mark moves one square to the right. Perhaps the button means “move one square.” Perhaps it means “move to the next empty square.” On an empty board the two ideas are indistinguishable. A million observations later you could have a very precise estimate of how indistinguishable they are.

Put something in the way.

That’s active investigation in miniature. Find a situation in which the predictions disagree. Sometimes you have to learn how to reach it first.

Can I predict what happens if I move? Can I choose a good move? Can I tell when my way of choosing has got worse?

### The extra 4,400 games

We trained a tic-tac-toe player on completed games. After a move it looks up the position that move would leave, treating rotations and reflections alike. It learns from the outcomes that followed such positions. The first checkpoint had played 600 games against itself. The second had played 5,000 in total.

We froze each version and gave it the same 80 games per opponent, half as each side. Here are two perfectly respectable ways of deciding whether it improved.

```chart After 5,000 games our player beats random play more often and draws against perfect play less often than after 600. Each point represents 80 held games.
{
  "height": 210,
  "data": {
    "values": [
      {
        "Training": "Untrained",
        "Outcome": "Wins vs random",
        "Games": 38
      },
      {
        "Training": "Untrained",
        "Outcome": "Draws vs perfect",
        "Games": 10
      },
      {
        "Training": "600 games",
        "Outcome": "Wins vs random",
        "Games": 69
      },
      {
        "Training": "600 games",
        "Outcome": "Draws vs perfect",
        "Games": 73
      },
      {
        "Training": "5,000 games",
        "Outcome": "Wins vs random",
        "Games": 76
      },
      {
        "Training": "5,000 games",
        "Outcome": "Draws vs perfect",
        "Games": 68
      }
    ]
  },
  "encoding": {
    "x": {
      "field": "Training",
      "type": "ordinal",
      "sort": null,
      "axis": {
        "title": null,
        "labelAngle": 0
      }
    },
    "y": {
      "field": "Games",
      "type": "quantitative",
      "scale": {
        "domain": [
          0,
          86
        ]
      },
      "axis": {
        "title": null,
        "tickCount": 5
      }
    },
    "color": {
      "field": "Outcome",
      "type": "nominal",
      "legend": {
        "title": null,
        "columns": 1
      }
    }
  },
  "layer": [
    {
      "mark": {
        "type": "line",
        "point": true
      }
    },
    {
      "mark": {
        "type": "text",
        "dy": -13
      },
      "encoding": {
        "text": {
          "field": "Games"
        }
      },
      "transform": [
        {
          "filter": "datum.Games !== 69 && datum.Games !== 68"
        }
      ]
    },
    {
      "mark": {
        "type": "text",
        "dy": 15
      },
      "encoding": {
        "text": {
          "field": "Games"
        }
      },
      "transform": [
        {
          "filter": "datum.Games === 69 || datum.Games === 68"
        }
      ]
    }
  ]
}
```

Against a perfect opponent a draw is the best possible result. Six draws turned into losses. One loss turned into a draw. The other 73 outcomes stayed where they were.

Here is one of the six. O moves next.

<figure class="plot">
<svg role="img" aria-label="O to play. Middle row X, O, empty. One X at bottom right. All other cells empty." viewBox="0 0 216 216" width="216" xmlns="http://www.w3.org/2000/svg">
<path d="M72 0V216M144 0V216M0 72H216M0 144H216" stroke="var(--muted)" fill="none"/><path d="M18 90L54 126M54 90L18 126M162 162L198 198M198 162L162 198" fill="none" stroke="var(--series-1)" stroke-width="6" stroke-linecap="round"/><circle cx="108" cy="108" r="22" fill="none" stroke="var(--series-2)" stroke-width="6"/>
</svg>
<figcaption>O to play. Top left or top right?</figcaption>
</figure>

The earlier player preferred the top left (+0.33 against zero for the top right). The later one preferred the top right (+0.30 against −0.21). Top left preserves a draw. Top right loses against perfect play.

In all six regressions the player strictly preferred a losing move to a drawable one. It had seen both. It was estimating returns against the fallible opponents it had met. Our second examiner was considerably less accommodating.

### What should trigger a repair?

Ebobo detected the regression by comparing the results of two frozen versions. Unmatched cohorts or a comparison without deterioration triggered nothing. The old games supplied the alarm and stayed out of training.

We supplied four remedies. Continue self-play. Mix opponents. Back up values through observed branches. Fall back when support is weak. Each started from the same checkpoint with a ceiling of 18,000 accepted moves.

On new development games, three remedies eliminated losses against perfect play. Confidence fallback lost 25 of 160. The mixed-opponent version won one more game against random play than the branch-based alternative, 153 to 152. That narrow margin decided the selection under the rule we had set in advance. It would be a stretch to say we had isolated a unique cause.

Then a separate referee ran a fresh panel. The selected player drew **160 of 160** against perfect play. The two previous checkpoints drew 146 and 130 on those same games. All 30 losses of the later checkpoint became draws. Against random play the repair won 147 and drew 13. The program accepted the repair and stored it in a disposable Ebonest registry. The episodes were new. The boards could recur.

This is what I mean by reflection here. Ebobo could detect a particular failure, run a set of interventions, train alternatives, choose one and check it on new games. We supplied the interventions and decided which tests a replacement had to pass. How much of that work could the machine do too?

## Has Ebobo learned to improve the way it investigates?

We fitted a small model to 110 earlier observation contexts. Its job was to estimate how many hypotheses an observation would eliminate. Training loss fell from 0.0378 to 0.0307. On 36 new groups every strategy identified 18 cases, ruled out the supplied family in three and left fifteen open. The learned policy spent 83 credits. Its predecessor spent 83. A simple greedy rule spent 79. An exact planner spent 78.

Fitting the predictor got easier. Choosing a useful observation didn’t.

I still want that list of four newly broken digits from the beginning of this article. If we discard it and keep the average, what exactly is the next investigator supposed to investigate?

---

[Ebo research notes](blog-ebo-notes.html) · 4 of 10

[← What should a machine keep after it’s solved a problem?](blog-ebo-notes-03-ebo.html)

[Why walk nine steps to push a box once? →](blog-ebo-notes-05-composition.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
