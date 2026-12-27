---
title: When is it cheaper to find out twice?
date: 2026-12-27
summary: Unicode, civil time and package resolution give Ebobo a rather good reason to leave some things alone. Ebonet asks the same question about moving work.
---

If you’re planning to do something a hundred times, surely it’s worth learning how to do it once?

That depends on how good your existing software is.

## What was the cheapest correct answer?

Take a Unicode character and ask which scripts it can belong to. Reading the main script property sounds reasonable. There’s also a list of script extensions. On 36 later queries from six ranges, ignoring those extensions gave us two wrong answers.

In Ebobo’s research tests we gave one procedure a budget to acquire the operation and another a cache of the exact data. Both got all 36 right. We charged for obtaining and using the operation. The cache won. Reading everything afresh ran into the budget halfway through.

<figure class="plot" id="costs">
<div class="research-panels">
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Unicode · 36 requests">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Unicode · 36 requests</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Exact cache · 36 correct</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">216 credits</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="97.92" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Acquisition · 36 correct</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">253</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="114.69333333333333" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Scan · 18 correct</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">600</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Civil time · 36 requests">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Civil time · 36 requests</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Fixed probes · 35 correct</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">411 credits</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="167.85585585585585" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Exact cache · 35 correct</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">502</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="205.02102102102103" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Acquisition · 32 correct</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">666</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
</svg>
</div>
<figcaption>Two experiments on published data. Each compared strategies under its own accounting rules. Lower cost is better within each panel.</figcaption>
</figure>

Now suppose you have three possible time zones and a source whose identity is hidden. You can ask for the UTC offset on particular dates. Two zones that agree in January might disagree in July. Which dates are worth paying for?

We constructed twelve groups of three zones from real IANA data. The fixed probes and the exact planner with a cache each got 35 out of 36, declining one. The procedure that paid to acquire a reusable operation declined four. Nobody gave a wrong answer. Both sides used Python’s ZoneInfo for time-zone semantics. This was a host experiment in choosing observations.

One more attempt. Which file does an npm package actually export for a request? On 30 later requests a native graph operation, an exact parser with a cache and Node’s resolver all agreed with the reference. They cost 110, 74 and 72 experimental credits respectively. The credits count work under each protocol. You can’t spend them in the next experiment.

If I leave the existing resolver out of the comparison, I can make a rather better case for acquiring one.

## I have written. Yesterday I …?

Sometimes the interesting discovery is which question to ask. Suppose you need the past tense of an English verb and you’re allowed to ask for its past participle. “I have walked” gives you “yesterday I walked” for free. “I have written” is a little less cooperative.

In a development experiment with [UniMorph English](https://github.com/unimorph/eng/tree/66e0e9e8e2dcd196da081a25a48e5c1fe3d8b49b) we tried that extremely sophisticated algorithm. Ask for the participle. Copy it.

<figure class="plot" id="verbs">
<div class="research-panels">
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Correct past forms">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Correct past forms</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Nearest edit</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">25</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="212.5" height="8" rx="5" fill="var(--series-3)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Copy participle</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">31</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="263.5" height="8" rx="5" fill="var(--series-4)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Require a unique answer</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">28</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="238" height="8" rx="5" fill="var(--series-1)" opacity="1"/>
</svg>
<svg viewBox="0 0 284 183" width="284" height="183" role="img" aria-label="Incorrect answers">
<text x="6" y="20" font-size="16" font-weight="700" fill="var(--ink)" text-anchor="start">Incorrect answers</text>
<text x="6" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Nearest edit</text>
<text x="278" y="49" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">7</text>
<rect x="6" y="57" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="57" width="238" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
<text x="6" y="97" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Copy participle</text>
<text x="278" y="97" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">1</text>
<rect x="6" y="105" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="105" width="34" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
<text x="6" y="145" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Require a unique answer</text>
<text x="278" y="145" font-size="14" font-weight="650" fill="var(--ink)" text-anchor="end">0</text>
<rect x="6" y="153" width="272" height="8" rx="5" fill="var(--line)" opacity="1"/>
<rect x="6" y="153" width="0" height="8" rx="5" fill="var(--series-2)" opacity="1"/>
</svg>
</div>
<figcaption>Thirty-two English verbs, three host-side strategies. The examples in the text illustrate the distinction. The counts come from the development experiment.</figcaption>
</figure>

The copy rule got 31 out of 32. An active procedure made no mistakes but left four open. Under the prices we set for observations and wrong answers, copying won. We’d found a genuinely informative question. We hadn’t found a convincing reason to learn a more elaborate policy for asking it.

## Where should a computation run?

Imagine Ebobo has found sixteen plausible explanations for a mismatch. Can we try them on sixteen devices?

I don’t want to rewrite the investigation as a distributed application every time another device becomes available. I want to write the computation once in Ebo. If the inputs are already on a worker, send it the operation. If the operation is there, perhaps all we need to send is the changed input. If moving either costs more than executing it here, leave it alone.

That’s the idea behind **Ebonet**. A transparent choice of where to run something still has to respect what the program is allowed to read, which version is available, and whether the result belongs to the current request.

In one prototype a planner reads ordinary Ebo calls, proposes how to split them between two local processes and checks a certificate in Lean before dispatch. That check concerns the proposed plan. The cost of carrying it out is a different question. In one test we divided the iterations of an uneven numerical reduction between two persistent workers. At 32,768 iterations the median went from 62.75 to 67.73 microseconds. Slower. At a million it went from 1.868 to 1.517 milliseconds. Moving the whole heavy branch to the other worker took 1.881 milliseconds.

Same program. Same two workers. Three quite different answers to “should we distribute this?”

```chart Uneven reduction on two local workers. Each point divides the median direct time by the median split time over 144 paired observations. Above 1 the split was faster. Horizontal scale is logarithmic.
{
  "height": 226,
  "data": {
    "values": [
      {
        "Iterations": 16384,
        "Speedup": 0.7429
      },
      {
        "Iterations": 18433,
        "Speedup": 0.7682
      },
      {
        "Iterations": 20480,
        "Speedup": 0.8031
      },
      {
        "Iterations": 22529,
        "Speedup": 0.8198
      },
      {
        "Iterations": 24576,
        "Speedup": 0.8759
      },
      {
        "Iterations": 28672,
        "Speedup": 0.9067
      },
      {
        "Iterations": 30001,
        "Speedup": 0.906
      },
      {
        "Iterations": 32768,
        "Speedup": 0.9265
      },
      {
        "Iterations": 40960,
        "Speedup": 0.9699
      },
      {
        "Iterations": 49152,
        "Speedup": 1.0093
      },
      {
        "Iterations": 50001,
        "Speedup": 1.0082
      },
      {
        "Iterations": 65536,
        "Speedup": 1.0588
      },
      {
        "Iterations": 98304,
        "Speedup": 1.122
      },
      {
        "Iterations": 100001,
        "Speedup": 1.1148
      },
      {
        "Iterations": 131072,
        "Speedup": 1.1401
      },
      {
        "Iterations": 262144,
        "Speedup": 1.1868
      },
      {
        "Iterations": 524288,
        "Speedup": 1.2183
      },
      {
        "Iterations": 750001,
        "Speedup": 1.229
      },
      {
        "Iterations": 999999,
        "Speedup": 1.2272
      },
      {
        "Iterations": 1000000,
        "Speedup": 1.2311
      }
    ]
  },
  "layer": [
    {
      "mark": {
        "type": "rule",
        "strokeDash": [
          5,
          4
        ],
        "color": "#969199"
      },
      "encoding": {
        "y": {
          "datum": 1
        }
      }
    },
    {
      "mark": {
        "type": "line",
        "point": {
          "filled": true,
          "size": 42
        }
      },
      "encoding": {
        "x": {
          "field": "Iterations",
          "type": "quantitative",
          "scale": {
            "type": "log",
            "base": 2
          },
          "axis": {
            "values": [
              16384,
              65536,
              262144,
              1000000
            ],
            "format": "~s",
            "labelAngle": 0
          }
        },
        "y": {
          "field": "Speedup",
          "type": "quantitative",
          "scale": {
            "zero": false,
            "domain": [
              0.7,
              1.3
            ]
          }
        }
      }
    }
  ]
}
```

For a tiny neural network we chose the split ourselves. One process computed six hidden activations. Another used them to compute four outputs. All ten numbers matched an independent rational calculation. Those 48 bytes of activations cost 1,258 bytes of traffic once we included control messages, forwarding and the result. The layers ran in sequence.

These are local experiments. Automatic placement and exchange of arbitrary computations, models and data across different devices is still the goal.

There’s another problem with sending out sixteen experiments. If the first one rules out a hypothesis, what do you do with a perfectly good answer to a question you’re no longer asking?

An [event](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/docs/reactive.md) needs an identity, a revision and a consumer. A channel has to cope with a consumer that falls behind. Acknowledging delivery and accepting a result into the current investigation are two separate decisions. You can see why without a second machine.

```graph Measured local neural split. Six activations crossed a process boundary. The second layer needs the first layer to finish.
digraph {
 a [label="Worker A\nHidden layer"]; b [label="Worker B\nOutput layer"]; c [label="Four outputs"]; a -> b [label="6 values · 48 bytes"]; b -> c
}
```

## How many times did I send you seven?

A local Ebo process emitted 7. The receiver added it to a running total. Then we lost the reply. The sender tried again. What should the total be?

Seven. A moment later the same program emitted 7 again. Now what should the total be?

Fourteen.

<figure class="plot" id="receive">
<div class="research-choices" role="group" aria-label="Choose an example">
<label><input id="receive0" type="radio" name="receive" checked>First 7</label>
<label><input id="receive1" type="radio" name="receive">Retry</label>
<label><input id="receive2" type="radio" name="receive">New 7</label>
<label><input id="receive3" type="radio" name="receive">Add 11</label>
<label><input id="receive4" type="radio" name="receive">Cancel</label>
</div>
<div class="state s0">
<div class="research-panels">
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Receiver total">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Receiver total</text>
<text x="142" y="83" font-size="52" font-weight="650" fill="var(--series-1)" text-anchor="middle">7</text>
<text x="142" y="125" font-size="15" font-weight="650" fill="var(--ink)" text-anchor="middle">First delivery</text>
</svg>
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Event history">
<rect x="4" y="3" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.19"/>
<text x="12" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 1</text>
<text x="270" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="31" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="49" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Retry 1</text>
<text x="270" y="49" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+0</text>
<rect x="4" y="59" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="77" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 3</text>
<text x="270" y="77" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+7</text>
<rect x="4" y="87" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="105" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 4</text>
<text x="270" y="105" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+11</text>
<rect x="4" y="115" width="276" height="25" rx="5" fill="var(--series-2)" opacity="0.035"/>
<text x="12" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 5</text>
<text x="270" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+7, then cancel</text>
</svg>
</div>
</div>
<div class="state s1">
<div class="research-panels">
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Receiver total">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Receiver total</text>
<text x="142" y="83" font-size="52" font-weight="650" fill="var(--series-1)" text-anchor="middle">7</text>
<text x="142" y="125" font-size="15" font-weight="650" fill="var(--ink)" text-anchor="middle">Same revision</text>
</svg>
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Event history">
<rect x="4" y="3" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 1</text>
<text x="270" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="31" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.19"/>
<text x="12" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Retry 1</text>
<text x="270" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+0</text>
<rect x="4" y="59" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="77" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 3</text>
<text x="270" y="77" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+7</text>
<rect x="4" y="87" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="105" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 4</text>
<text x="270" y="105" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+11</text>
<rect x="4" y="115" width="276" height="25" rx="5" fill="var(--series-2)" opacity="0.035"/>
<text x="12" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 5</text>
<text x="270" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+7, then cancel</text>
</svg>
</div>
</div>
<div class="state s2">
<div class="research-panels">
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Receiver total">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Receiver total</text>
<text x="142" y="83" font-size="52" font-weight="650" fill="var(--series-1)" text-anchor="middle">14</text>
<text x="142" y="125" font-size="15" font-weight="650" fill="var(--ink)" text-anchor="middle">Different revision</text>
</svg>
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Event history">
<rect x="4" y="3" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 1</text>
<text x="270" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="31" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Retry 1</text>
<text x="270" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+0</text>
<rect x="4" y="59" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.19"/>
<text x="12" y="77" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 3</text>
<text x="270" y="77" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="87" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="105" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 4</text>
<text x="270" y="105" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+11</text>
<rect x="4" y="115" width="276" height="25" rx="5" fill="var(--series-2)" opacity="0.035"/>
<text x="12" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 5</text>
<text x="270" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+7, then cancel</text>
</svg>
</div>
</div>
<div class="state s3">
<div class="research-panels">
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Receiver total">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Receiver total</text>
<text x="142" y="83" font-size="52" font-weight="650" fill="var(--series-1)" text-anchor="middle">25</text>
<text x="142" y="125" font-size="15" font-weight="650" fill="var(--ink)" text-anchor="middle">Initial request lost</text>
</svg>
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Event history">
<rect x="4" y="3" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 1</text>
<text x="270" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="31" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Retry 1</text>
<text x="270" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+0</text>
<rect x="4" y="59" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="77" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 3</text>
<text x="270" y="77" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="87" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.19"/>
<text x="12" y="105" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 4</text>
<text x="270" y="105" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+11</text>
<rect x="4" y="115" width="276" height="25" rx="5" fill="var(--series-2)" opacity="0.035"/>
<text x="12" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="start">Revision 5</text>
<text x="270" y="133" font-size="14" font-weight="500" fill="var(--muted)" text-anchor="end">+7, then cancel</text>
</svg>
</div>
</div>
<div class="state s4">
<div class="research-panels">
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Receiver total">
<text x="142" y="18" font-size="15" font-weight="650" fill="var(--muted)" text-anchor="middle">Receiver total</text>
<text x="142" y="83" font-size="52" font-weight="650" fill="var(--series-1)" text-anchor="middle">32</text>
<text x="142" y="125" font-size="15" font-weight="650" fill="var(--ink)" text-anchor="middle">Effect already applied</text>
</svg>
<svg viewBox="0 0 284 144" width="284" height="144" role="img" aria-label="Event history">
<rect x="4" y="3" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 1</text>
<text x="270" y="21" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="31" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Retry 1</text>
<text x="270" y="49" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+0</text>
<rect x="4" y="59" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="77" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 3</text>
<text x="270" y="77" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7</text>
<rect x="4" y="87" width="276" height="25" rx="5" fill="var(--series-3)" opacity="0.035"/>
<text x="12" y="105" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 4</text>
<text x="270" y="105" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+11</text>
<rect x="4" y="115" width="276" height="25" rx="5" fill="var(--series-2)" opacity="0.19"/>
<text x="12" y="133" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="start">Revision 5</text>
<text x="270" y="133" font-size="14" font-weight="500" fill="var(--ink)" text-anchor="end">+7, then cancel</text>
</svg>
</div>
</div>
<figcaption>A local delivery trace. Revision 2 was silent. The last cancellation prevented acknowledgment after the receiver had already changed its total.</figcaption>
</figure>

The receiver could tell a repeated attempt from a new event because it kept the identity of the last effect. On the final event the sender cancelled while the reply was still outstanding. The receiver had already added the value. Cancelling the acknowledgment didn’t subtract it again.

This test had one pending output, a retained receiver and at most three attempts. Both ends of the transport ran in one local controller. In a separate experiment we included the cost of checking the program at the receiving end. Even with a warm cache, splitting the work won only 13 of 36 paired calls. We kept those two computations on one worker.

There’s a perfectly respectable result here even if we never send a byte across the network. A decision to run locally can be the right result of a distributed execution system. I’d like to see the estimate and the actual cost side by side the next time it has to choose.

---

[Ebo research notes](blog-ebo-notes.html) · 7 of 10

[← What did the sensor tell you when it said nothing?](blog-ebo-notes-06-inference.html)

[When I sort the table, where does my selection go? →](blog-ebo-notes-08-eboscope.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
