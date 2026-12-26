---
title: What did a checkers program know about chess?
date: 2026-12-27
summary: A program we used in checkers found mate in two in chess. What did it actually learn, what did we give it, and how would you tell the difference?
---

White has a king on f3 and a queen on c6. Black has a king on h1. White to move and mate in two.

<figure class="plot">
<svg role="img" aria-label="White king f3, white queen c6, black king h1. White to move." viewBox="0 0 359 359" width="359" xmlns="http://www.w3.org/2000/svg">
<defs><pattern id="pos-chess" width="84" height="84" patternUnits="userSpaceOnUse"><path d="M42 0H84V42H42ZM0 42H42V84H0Z" fill="var(--series-1)" opacity=".23"/></pattern></defs>
<g transform="translate(23 0)"><rect width="336" height="336" fill="url(#pos-chess)" stroke="var(--line)"/>
<g text-anchor="middle" font-size="13" fill="var(--muted)"><text x="-13" y="26">8</text><text x="21" y="354">a</text><text x="-13" y="68">7</text><text x="63" y="354">b</text><text x="-13" y="110">6</text><text x="105" y="354">c</text><text x="-13" y="152">5</text><text x="147" y="354">d</text><text x="-13" y="194">4</text><text x="189" y="354">e</text><text x="-13" y="236">3</text><text x="231" y="354">f</text><text x="-13" y="278">2</text><text x="273" y="354">g</text><text x="-13" y="320">1</text><text x="315" y="354">h</text></g>
<g transform="translate(105 105)" fill="#fff" stroke="#30263b" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round"><path d="M-11 8L-16 -9L-7 -2L0 -13L7 -2L16 -9L11 8ZM-11 8H11L13 13H-13Z"/><circle cx="-16" cy="-10" r="2"/><circle cy="-14" r="2"/><circle cx="16" cy="-10" r="2"/></g>
<g transform="translate(231 231)" fill="#fff" stroke="#30263b" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round"><path d="M0 -6V-16M-4 -12H4" stroke="var(--ink)" stroke-width="2.6"/><path d="M-10 8C-22 -5 -8 -10 0 -5C8 -10 22 -5 10 8ZM-10 8H10L13 13H-13Z"/></g>
<g transform="translate(315 315)" fill="#24202c" stroke="var(--ink)" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round"><path d="M0 -6V-16M-4 -12H4" stroke="var(--ink)" stroke-width="2.6"/><path d="M-10 8C-22 -5 -8 -10 0 -5C8 -10 22 -5 10 8ZM-10 8H10L13 13H-13Z"/></g>
</g>
</svg>
<figcaption>White to move and mate in two. A synthetic position from the held chess test.</figcaption>
</figure>

<details>
<summary>What happened when we played the position twice?</summary>

**First attempt** 1. Qc1+ Kh2 2. Qh6+

Two checks. Black can still move. Our three half-moves are up.

**Second attempt** 1. Qc2 Kg1 2. Qg2#

The first move gives no check at all. From c2 the queen covers h2 and g2, leaving the king just g1. On g2 the queen gives mate, protected by the king on f3.

These are the actual lines played against a defender trying to delay mate. A replay shows one path. Establishing that the win is forced requires accounting for every legal reply.
</details>

The first player used a policy we’d trained on chess endgames. The second used a program we had just taken out of a checkers experiment.

I can make that sound impressive in about ten seconds. Put a chess program in a directory called `checkers`.

**How would you tell whether I’d cheated?**

You would want the program, obviously. You would want to see what went into it. A helpful little field called “best move” would rather spoil the result. You might ask how we chose this position, how much work each player did, what happened on the other positions, and whether the checkers program still worked afterwards.

That’s a good start on a specification for the system we’re building.

## What do you have to keep?

Suppose I give you the answer `16`. A count, an area, yesterday’s score? What would you have to know to use it again?

Run this [example from Ebo](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/integration/reflection/square.ebo). I’ve added the last line to ask for the answer. Try changing 4 to 5.

```ebo
square(x) = x * x.

a = 4.
b = square(a).
c = b + 0.
c.
```

Ask for `c` and the answer is 16. Ask about the program and you can get a graph. A graph is a collection of things and named relationships among them. In this one, multiplication has a left input and a right input. There are two occurrences of `x`. Both refer to the same parameter.

That sounds fussy until you try to represent the expression as “multiplication uses x.” Put that fact in a set twice and you have one fact. One of your operands has just disappeared. Change multiplication to subtraction and you will also want to know which operand came first.

```graph Two uses of x refer to one parameter. The left and right inputs of the product have separate identities.
digraph {
  product [label="Multiply"]
  a [label="First use of x"]
  b [label="Second use of x"]
  x [label="Parameter x" class="strong"]
  product -> a [label="left"]
  product -> b [label="right"]
  a -> x [label="refers to"]
  b -> x [label="refers to"]
}
```

Ebo is a **graph-native computation language**. You write functions, match patterns, work with tensors and describe relationships. You can also quote program syntax, query a resolved computation as RDF, and use an Ebo program to propose a transformation of another program. RDF gives us a common way to say that one identified thing has a particular relationship to another. And right away you have a design decision to make. Are those two uses of `x` the same thing?

In the [reflection example](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/integration/reflection), an optimizer proposes a sequence of steps, including eliminating the addition of zero. A separate process can check the certificate against the original source and the requested binding without running the optimizer again. It gets 16. Even changing the formatting means rebuilding the certificate, because this particular check binds to the source bytes.

### Can I change a program with a program?

[Last time](https://lyxsus.github.io/ebo/blog-ebo-reads-itself.html) we let you change Ebo’s parser. Now try changing a program while keeping the old one alive.

```ebo
...std::prelude.
...std::logic::prelude.

source = "...std::prelude. pub twice(x:Int):Int=x*2.".
old = reflect(parseProgram(source)).
new = reviseProgram(old, [(start:40, end:41, text:"3")]).
call(g) = invokeGraph(g, "twice", [21],
    (inputs:["Int"], output:"Int", fuel:1000)).
[call(old), call(new), call(old)].
```

The result is `[42, 63, 42]`. Change the replacement text to `"4"` and run it again. Only the middle answer changes. The function is still called `twice`, which tells you roughly how much faith to put in a function name.

This [second kind of graph](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/docs/graph-program.md) records exact syntax, including the tokens. It’s different from the resolved graph above. We replace one byte, parse again and invoke each version in a fresh evaluator with explicit types and a work budget. External imports are refused. This is a bounded language facility, with no operating-system isolation of its own.

That gives us a practical way to propose a repair without destroying the evidence against the original. It also explains why I care about apparently small language changes. You can now name the terms you import from a vocabulary and declare classes and properties that become ordinary RDF facts. A program can ask what those declarations say.

We can let a neural model propose a transformation, or put one inside a program to estimate whether a push will succeed. Its version, inputs and outputs have identities alongside the arithmetic and the evidence from the world. That’s the **neurosemantic** part.

**White-box** describes what you can inspect and intervene on. Which checkpoint ranked these alternatives? What observations did it receive? Which program did we actually run? Can we replace the ranker with a simple rule and measure the difference? I call this **white-box neurosemantic computation**. It still won’t tell me what an individual weight is thinking.

**Ebo** runs these computations. **Ebobo** investigates, fits models and assembles programs. **Ebonest** stores the graph, including executable skills and their evidence. **Eboscope** lets a person inspect and operate on it. Our document experiments, **Apprentice**, give all four a particularly fussy reader to satisfy.

All the code in this work is AI-assisted. We designed the tasks, chose representations, supplied algorithms and wrote acceptance tests. When I say something was learned, I’ll try to tell you exactly what we left for the machine to figure out.

The [Ebo source](https://github.com/lyxsus/ebo) is public. You can run and edit the three examples in this post. The detailed records behind the wider experiments are still internal, so the examples won’t reproduce the scores reported here.

## A machine can learn the wrong lesson quite accurately

Imagine an unfamiliar board. Press a button and a mark moves one square to the right. Perhaps the button means “move one square.” Perhaps it means “move to the next empty square.” On an empty board the two ideas are indistinguishable. A million observations later you could have a very precise estimate of how indistinguishable they are.

Put something in the way.

That’s active investigation in miniature. Find a situation in which the predictions disagree. Sometimes you have to learn how to reach it first.

Can I predict what happens if I move? Can I choose a good move? Can I tell when my way of choosing has got worse?

For the first question we gave a small neural operator a Gomoku position and an action. Its job was to predict 32 local spatial relations after that action. All 32 had to agree with the reference for the example to count. On a synthetic panel of 128 held snapshots, the eight-parameter operator went from zero exact vectors to 127 after 96 updates, then 128 after another 96. We supplied the representation, the action and the target definition. Ask this operator where to play and you have called the wrong function.

What if we don’t give it a board? In six new synthetic worlds we supplied a bounded search over possible image alignments and allowed calibration moves in each. Learning about obstacles took exact image predictions from 213 to 232 out of 232. The investigator identified the goal in only five worlds.

On eight separate PushWorld puzzles, the player had to plan from a single initial image after learning from development feedback. It recovered the objects and their target assignments on all eight. How many did it solve? **Two.** A patch lookup solved none. A planner given the geometry and transition rule solved three. All 49 moves in the two successful routes checked out. On one unsolved puzzle the surviving models disagreed at the last step of a 22-move solution. Refusing to make up a transition was correct. It also cost us the game.

### The extra 4,400 games

For the second question we trained a tic-tac-toe player on completed games. After a move it looks up the position that move would leave, treating rotations and reflections alike. It learns from the outcomes that followed such positions. The first checkpoint had played 600 games against itself. The second had played 5,000 in total.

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

The earlier player preferred the top left, scoring it about +0.33 against zero for the top right. The later one scored the top left −0.21 and the top right +0.30. Top left preserves a draw. Top right loses against perfect play.

All six regressions involved moves the player had seen. In each case it strictly preferred a losing move to a drawable one. There was no unlucky tie to blame. Self-play had taught it about returns against the succession of fallible opponents it had actually met. Our second examiner was considerably less accommodating.

### What should trigger a repair?

An Ebo program detected the regression. Unmatched cohorts or a comparison without deterioration triggered nothing. The old games supplied the alarm and stayed out of training.

We supplied four remedies. Continue self-play. Mix opponents. Back up values through observed branches. Fall back when support is weak. Each started from the same checkpoint with a ceiling of 18,000 accepted moves.

On new development games, three remedies eliminated losses against perfect play. Confidence fallback lost 25 of 160. The mixed-opponent version won one more game against random play than the branch-based alternative, 153 to 152. That narrow margin decided the selection under the rule we had set in advance. It would be a stretch to say we had isolated a unique cause.

Then a separate referee ran a fresh panel. The selected player drew **160 of 160** against perfect play. The two previous checkpoints drew 146 and 130 on those same games. All 30 losses of the later checkpoint became draws. Against random play the repair won 147 and drew 13. The program accepted the repair and stored it in a disposable Ebonest registry. The episodes were new. The boards could recur.

That is a small, operational meaning of self-reflection. A system noticed something about its own behaviour, spent a bounded budget investigating it and changed what it would do next.

## Two operators walk into a warehouse

In Sokoban a player walks around a warehouse and pushes crates onto goals. A useful walk can take you away from a goal because the only way to push a crate east is to get to its west. A program that understands pushing alone can spend a long time admiring the wrong side of a box.

We trained two four-parameter neural gates from 192 observed simulator transitions. One estimates when walking applies, the other when pushing applies. Changes between boards supplied the patterns of cells to update. We supplied the wiring and a breadth-first search that could try sequences of those operations.

On twelve fresh synthetic development layouts the walking-only and pushing-only systems each proposed zero complete routes. Together they solved all twelve. A second implementation checked every one of the 113 executed moves. A joint seven-parameter model and an exact reference also solved all twelve in 113 moves. Splitting the skill made its parts available for reuse. It bought us no advantage on this score.

### Who connected the parts?

We did. Next we let a program build a graph by filling missing inputs with compatible operations. It can start at “combine two decisions” and work backwards to find something that produces each one.

A six-parameter ranker learned from 24 evaluated constructions across six development groups. With a budget of two completed proposals, the untrained ranker failed both a document-derived numerical task and a game task. The fitted ranker found a working composition first on each. A simple rule that favoured branching also solved both, using two attempts on the document and one on the game. Everyone still explored the same small spaces of partial graphs.

What if the library only knows how to take the left decision, the right decision, or either, and the task requires both? A tiny neural operator learned the missing behaviour from all four binary pairs. That exhausts this particular universe.

### Agreement is a dangerous stopping rule

There is a more subtle failure. A handful of explanations may agree on everything you can currently see because they all omit the same thing.

We tried a learned observation selector on synthetic push chains. In a fresh paired comparison the original version got 25 of 36 predictions right after 16 observations. We let a richer family of explanations challenge a unanimous answer and request another observation. With the selector frozen, accuracy rose to 36 of 36. It took 36 observations. A deterministic controller that split the alternatives by their predicted answers tied that result with the same allowance.

In a separate PushWorld experiment the investigator faced a surprisingly practical difficulty. Two surviving rules disagreed about long chains of objects. One stopped expanding contacts after three layers. The other kept adding anything touched by an already moving object until the set stopped changing. All immediately available tests gave the same answer.

We extended the search to positions reachable by steps on which both rules agreed. This is a useful trick. You can get somewhere interesting without assuming the very thing you went there to find out.

The investigator chose a route and tried a push. The limited rule predicted a blockage. Five objects moved. Three informative probes had cost sixteen real actions, including the journey to each test. The investigator could now select the second rule from the six we had supplied. On four new geometries it predicted 128 of 128 transitions. The previous consensus got 127 right and declined one. The exact reference got all 128.

What should be in a skill registry? For this rule Ebonest stored the executable, its purpose, its version, the types of the board and action, and a digest of the evidence. Another investigator, with a separately frozen task, needed to move labelled cargo while protecting one shipment and returning to a dock. A transition rule by itself cannot return a route. The investigator had to retrieve a compatible version, check its identity and put it inside a planner.

The old neural components got one of nine outcomes right. A stronger single-contact model got three. The composition got all nine, as did a planner given the exact rule. Six goals were reached, two were correctly judged unreachable and one malformed board came back unknown. The verifier checked 56 moves on the shortest routes. A separate test offered the resolver two equally qualified bindings. It refused to choose.

Can a system build with a skill it composed earlier? We gave a deterministic search procedure a registry of 31 verified graphs and two synthetic arithmetic tasks. In one, the first candidate agreed with the sparse examples. Then it predicted that it should decline an input whose observed result was 13/64. It rejected that candidate, exhausted its preferred generation and went back to older components. Both final compositions passed all 64 held checks between them, including 16 refusals. A fresh process retrieved them and passed another 24. The library grew to 33. The strategy for exploring it was still ours.

<details>
<summary>Can the same method learn the moves of a four-dimensional puzzle?</summary>

Consider a cube whose stickers arrive as an ordered list of colours. A turn is an opaque action identifier. We told the investigator to look for permutations of the list. We withheld the geometry and the meaning of the actions.

A single red sticker can be hard to follow in a crowd of red stickers. Try the same turn on several arrangements and each position acquires a history of colours. Once those histories differ, the investigator can match where each one went.

With 36 observed pairs for a 2×2 cube and 48 for a 3×3 it recovered twelve turns on each. A supplied search solved ten new short scrambles per cube. A separate geometric simulator agreed with all 104 predicted intermediate states.

Which stickers always travel together? On the 2×2 the program found eight groups of three. Ignore a few groups and the smaller puzzle gives you a lower bound. If even the easy version takes five moves, don’t bother looking for a four-move solution.

On 36 fixed-corner positions at certified distances of six to fourteen turns, these partial goals cost 104,501 state expansions. A stronger search-only control added afterwards needed 203,940. Both solved every case optimally. Building tables costs work up front, and a fixed choice of groups tied the selection based on earlier examples.

Then we gave the acquisition procedure a fourth dimension. On a simulated 2×2×2×2 puzzle, 144 paired observations recovered 48 transformations and sixteen groups of four stickers. A bounded search solved twelve new scrambles of two to five turns. The acquisition and grouping procedures travelled. The previous planner’s choice of partial goals stayed home.

</details>

## What the checkers program knew about chess

We can now come back to the queen on c6.

Four attempts to improve a more general checkers player had failed our requirements for finishing games or retaining earlier performance. A better short rollout is cold comfort if the player subsequently spends the evening moving the same king back and forth.

We narrowed the problem. Given a legal position and a limit on the number of moves, can we force a win before the limit? For this question, the decisive difference between your move and mine is a single word.

- On **my** turn I need **one** move that leads to a win.
- On **your** turn I need **every** legal reply to lead to a win for me.

Start at positions where the referee has observed a win. Work backwards. At my turn take the shortest winning continuation. At yours allow for the longest delay. In checkers a compulsory continuation can leave the same player in control, so each node records whose choice it is. Simply alternating players at every edge would give a beautifully neat solution to a different game.

Here’s the bit I care about. Imagine that we have examined two of your replies and both lose. Can I declare victory? Only if those are all your replies. On my turn, one demonstrated winning option can suffice even if I have neglected seventeen others. **Completeness is a fact about the observation, and the computation needs that fact as input.**

If the horizon expires without a win, the claim fails within that bound. The game itself might still be winnable. If a necessary reply is missing, the answer can remain unknown. Try changing `complete` to `false` below. The two observed replies still lose for the defender. The claim that we have a forced win disappears. This little Ebo example isolates the test at one defender node. Each Boolean says whether we can force a win after that reply.

```ebo
...std::prelude.
...std::collections.

complete = true.
replies = [true, true].
wins = [r for r in replies if r].
forced = complete & count(replies) > 0 & count(wins) == count(replies).
forced.
```

A `false` here only says the evidence doesn’t establish a win. The full solver keeps “unknown” separate from “known to fail.” We tested incomplete menus separately.

Did the machine invent this algorithm? No. We supplied it. We also supplied the legal-move interfaces and the contract for reporting successors and terminal outcomes. The running system built the graph from observed branches, computed the winning region and distances, and selected moves. An independent referee certified eligible positions and checked play. Its solution labels and recommended moves were withheld from the solver.

### Two boards, one program

Among 96 held synthetic king layouts, an independent procedure found 33 nontrivial forced wins. We took the first twelve by a rule fixed before seeing the player’s scores. We don’t know how often ordinary play reaches these positions.

In the recorded example below, the previous policy starts with the upper right king and eventually repeats a position. The proof plan starts with the lower king. Here the diagram uses the simulator’s row-major cell numbers, zero at the upper left. A and B are our kings. The cross marks the defender.

<figure class="plot">
<svg role="img" aria-label="Checkers kings on cells 21 and 60 for the player to move and 49 for the defender. Arrows show the two alternative opening moves." viewBox="0 0 359 359" width="359" xmlns="http://www.w3.org/2000/svg">
<defs><pattern id="pos-checkers" width="84" height="84" patternUnits="userSpaceOnUse"><path d="M42 0H84V42H42ZM0 42H42V84H0Z" fill="var(--series-1)" opacity=".23"/></pattern></defs>
<g transform="translate(23 0)"><rect width="336" height="336" fill="url(#pos-checkers)" stroke="var(--line)"/>
<g text-anchor="middle" font-size="13" fill="var(--muted)"><text x="-13" y="26">0</text><text x="21" y="354">0</text><text x="-13" y="68">8</text><text x="63" y="354">1</text><text x="-13" y="110">16</text><text x="105" y="354">2</text><text x="-13" y="152">24</text><text x="147" y="354">3</text><text x="-13" y="194">32</text><text x="189" y="354">4</text><text x="-13" y="236">40</text><text x="231" y="354">5</text><text x="-13" y="278">48</text><text x="273" y="354">6</text><text x="-13" y="320">56</text><text x="315" y="354">7</text></g>
<g transform="translate(231 105)"><circle r="17" fill="var(--series-1)"/><circle r="14" fill="none" stroke="white"/><text y="5" text-anchor="middle" fill="white" font-weight="bold" font-size="15">A</text></g>
<g transform="translate(189 315)"><circle r="17" fill="var(--series-1)"/><circle r="14" fill="none" stroke="white"/><text y="5" text-anchor="middle" fill="white" font-weight="bold" font-size="15">B</text></g>
<g transform="translate(63 273)"><circle r="17" fill="var(--series-2)"/><circle r="14" fill="none" stroke="white"/><text y="5" text-anchor="middle" fill="white" font-weight="bold" font-size="15">×</text></g>
<path d="M216 120L189 147M189 135V147H201" stroke="var(--muted)" fill="none" stroke-width="3"/><path d="M174 300L147 273M147 285V273H159" stroke="var(--series-1)" fill="none" stroke-width="3"/>
</g>
</svg>
<figcaption>The first move of each policy. Add the row label and the column number to get the cell. The old policy moved A. The winning plan moved B.</figcaption>
</figure>

The old player started with 21→28 and reached the six-displacement limit without winning. The winning line ran 60→51, 49→58, 51→42, 58→51, 42→60. The last jump captured the defender.

After qualification the system wrote the scoped skill to a disposable registry. We closed the registry, reopened it in a fresh process and retrieved the executable. Then we changed the game.

For chess we used python-chess for legal moves and a separate implementation, chess.js, to check them. The adapter had to turn moves, checks, mates and stalemates into the same kind of graph. The solver received the graph. **Its executable bytes were identical to the checkers version.** There was no intervening fit, weight update or edit. The registry records two contracts pointing to the same executable.

```graph The two games supply different legal actions. The same executable works backwards from the observed goals.
digraph {
  checkers [label="Checkers moves"]
  chess [label="Chess moves"]
  graphdata [label="Turn, replies, completeness,\nterminal result and horizon"]
  program [label="One stored program" class="strong"]
  answer [label="Win and distance,\nno win in time, or unknown"]
  { rank=same; chess; checkers }
  checkers -> graphdata
  chess -> graphdata
  graphdata -> program [class="strong"]
  program -> answer [class="strong"]
}
```

The chess test used synthetic positions with the black king in a corner, White to move, six king-and-queen versus king and six king-and-rook versus king. Again a separate procedure picked the first eligible cases in each group, requiring mate in two and excluding mate in one. The defender tried to delay the result as long as possible.

| Fresh held positions | Prior wins | Solver wins | Branches checked |
| --- | --- | --- | --- |
| Checkers king endings | 5/12 | 12/12 | 25,617 |
| Chess mate in two | 0/12 | 12/12 | 15,342 |

Every selected win matched the referee’s minimum worst-case distance. Four checkers draw controls and four chess stalemates produced no win claim. After another cold start the retrieved program reproduced the checked results on a 624-node chess graph and a 1,422-node checkers graph. The retained tic-tac-toe player drew all 32 new games against perfect play.

Please look at the last column. The solver examined far more branches than the previous policy, which scored the positions immediately after its moves. This experiment establishes executable reuse under a shared contract. An equal-compute contest would need a different comparison. It says nothing about anyone’s chess rating.

Now look at the opening move again. The solver never needed to know that a queen on c2 attacks h2. The chess interface had to know it well enough to leave that escape out of the king’s legal replies. That is precisely where you would look if the beautiful little proof turned out to be wrong.

## Known to whom?

The chess program could ask for every legal reply. Try asking a card player for a list of everything they know.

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

We tried the same idea with a noisy sensor moving through a three-cell corridor. With 24 permitted inspections during acquisition, the active version’s hidden-position log loss fell from 1.3332 to 0.8124 on 384 subsequent observations. It abstained 300 times and was confidently wrong ten times. Scheduling inspections in advance did nearly as well. I’d like to claim that choosing what to look at was the clever part. These results won’t let me.

## A missing company and a missing cosine

What if the answer is missing from the list altogether?

We searched [France’s business register](https://www.data.gouv.fr/dataservices/api-recherche-dentreprises) by name for 84 companies from [GLEIF](https://www.gleif.org/en/about/open-data). A separate identifier lookup supplied the answers. The matcher saw just names, towns, postcodes and opaque labels.

On 28 development queries it searched 336 rules, penalizing false links most heavily. It rejected 84 unsafe candidates and chose a gratifyingly dull rule. Require an exact name, agreement on either town or postcode, and a unique match.

On the next 28 queries it made 23 correct links and left five open. After we reopened the registry and retrieved the rule unchanged, it made 27 correct links on a third group of 28 and left one open. Across all three groups, including development, the unique-name baseline had 66 correct links, two false links and 16 deferrals. The selected rule had 76 correct, zero false and eight deferrals.

Why eight? Because the right company wasn’t in the returned candidates in any of those eight cases. How much would a better ranking function help? Exactly zero.

In three recorded name collisions the investigator asked for locality. Five candidates became one, three became one, two became one. The independent identifiers confirmed all three. “One candidate left in this response” and “only one such company exists” require very different evidence. It’s the defender’s missing reply again.

### What exactly did the PDF say?

Open NOAA’s two-page [General Solar Position Calculations](https://www.gml.noaa.gov/grad/solcalc/solareqns.PDF). A human reading a fraction uses the length of the bar to decide what belongs underneath. A stream of extracted text can give you every character and lose that one rather consequential fact.

In our Apprentice experiment we supplied 32 possible interpretations and a bounded grammar for arithmetic. The investigator chose five regions to inspect. The alternatives went from 32 to 16 to 8 to 4 to 2 to 1. Geometry resolved two fractions. Text settled the leap-year denominator and sign conventions.

One interpretation left. Are we done?

The zenith equation contains `cost(lat)`. I have a pretty good idea what the author intended. Do I want a calculator that silently edits its sources whenever it has a pretty good idea?

The program compiled seven equations, withholding zenith and the dependent azimuth. Across 36 fresh inputs all 252 values matched an independent transcription within 10⁻⁸. Six invalid inputs were refused.

A native search procedure turned the unresolved quantities into two search requests. One selected source was inaccessible. An independently printed equation on [page 4 of Sandia’s technical reference](https://www.sandia.gov/app/uploads/sites/167/2022/03/SGHAT_Technical_Reference-v6.pdf#page=4) let us compare two proposed readings, sine and cosine. Only cosine agreed after matching the variables and rearranging the expressions.

A separate layer used the previous calculator unchanged. On 36 new cases it supplied 72 additional angle values, checked against an independent vector calculation. All 252 earlier output strings survived.

Azimuth still had a problem. Put the observer at 45° north, set declination and hour angle to zero, and ask for the bearing clockwise from north. The literal expression gave 0°. The vector calculation gave 180°. This is a fairly large discrepancy if you’re deciding which way to face.

A later amendment used the convention in [Reda and Andreas, page 17](https://docs.nlr.gov/docs/fy08osti/34302.pdf#page=17). We checked it against vector geometry on 36 fresh cases and refused four direct cases where the bearing was undefined. That doesn’t improve the underlying approximate solar model. It does let us say exactly which reading of which source produced the bearing.

### A degree is a surprisingly complicated thing

Take 300 kelvin and convert it to degrees Celsius. Now take a *rise* of 300 kelvin and do the same thing. If your function has just subtracted 273.15 twice, you see the problem with a type called `Number`.

The first answer is 26.85 °C. The second is a rise of 300 °C.

The investigator found a unit equation in the [BIPM SI Brochure](https://www.bipm.org/documents/20126/41483022/SI-Brochure-9-EN.pdf/2d2b50bf-f2b4-9661-f402-5f9d66e4b507?version=7.0#page=19) and asked for the surrounding definitions on page 19. It acquired an exact rational conversion for absolute readings. Intervals and unspecified kinds were refused. We supplied the symbolic grammar, the clues for recognizing scope and the compiler. The equation supplied the offset.

A fresh process then received a different source, the [National Weather Service entry for Fahrenheit](https://marine.weather.gov/glossary.php?word=fahrenheit), and a request to convert kelvin to Fahrenheit. The new source supplied the Celsius-to-Fahrenheit part. With the earlier skill absent, the system declined all 78 valid inputs. With it available, the system retrieved the program from Ebonest, checked the evidence and connected the two operations.

All 78 results were exact. Six were deliberate boundary repeats from the earlier panel. Both versions refused all eight invalid inputs. A reference given the formula also got all 78 right.

Then we found two perfectly legal inputs to the first operation whose exact intermediate fractions were too large for the second. Both compositions refused. We had specified what the numbers meant and neglected to say enough about how big they could get.

So I’d like the ports to say something about ranges and precision too. Ideally we should catch that incompatibility when we wire the graph, before somebody types in the number.

## What survives an edit?

There’s a temptation to finish the story at the point where the answer is right. Now edit an input while the previous request is still running. Its answer arrives last. Which number do you see?

In a second calculator, built from two equations in a [USGS document](https://pubs.usgs.gov/sir/2010/5212/pdf/sir2010-5212.pdf#page=12), Eboscope generated an interface graph with three inputs and two results. A supplied interpreter rendered it. Each edit called the pinned Ebo program locally. The browser checked that the response belonged to the current edit. A late reply couldn’t replace a newer one. Eleven browser checks covered the interaction, with separate refusal checks for wrong units and invalid input.

That’s the difference between displaying a calculation and keeping a calculation true of what’s on the screen.

Now try a nastier edit. Pause the subscriber. Change A to B. Change B back to A. Resume.

What changed? If you compare the two snapshots, absolutely nothing. If B contradicted a source that somebody was relying on, you’ve just lost the most interesting event of the day.

We ran this across the four projects with synthetic facts, a live database writer and an open browser. Ebonest kept both revisions. Ebo’s [dependency scheduler](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/research/incremental) ran the affected parts of Ebobo’s calculation. Eboscope showed the intermediate change. Over six commits we needed six derived evaluations where rebuilding each time would have taken twelve, excluding initialization and recovery. Twice the evidence changed while the conclusion stayed the same. A duplicate delivery changed no cards. When compaction removed unread history, the subscriber had to take a new snapshot.

That last case matters just as much when asking two sources a question. In our federation tests a completed query with no matches and a failed request could both leave us with no new facts. Only the first justified an empty answer.

### What should the database remember?

Ebonest has to distinguish a logical change from a change in how bytes are stored. Replacing an operator should be visible to its users. Compressing the file that contains it should be a complete non-event as far as the mathematics is concerned.

Ebonest passed the first eight storage and query checks we set. They cover compressed dictionaries, packed columns, sharing between named graphs, adaptive compression, a bounded writer, bulk ingestion, graph-aware planning and incremental materialization. Two measurements explain why I wouldn’t summarize them with a single compression ratio.

On a measured workload the store chose to recode one frame from LZ4 to Zstandard. The payload shrank from 16,462 to 5,626 bytes. The enclosing part shrank from 985,399 to 974,563 bytes. That’s a 65.8% saving on the frame and 1.1% on the part. Readers already using the old view, a cold reopen and the logical revision all remained consistent.

On a synthetic ten-million-quad test, the writer limited additional compression allocations and left oversized candidates raw. After two deletions an independent decoder recovered all 9,999,998 live rows in each of four index orders and all 2,300,088 terms. Final allocated storage went **up** from 128.68 to 357.45 MB. The cap applies to compression work, not the whole process. Streaming the oversized cases efficiently is still open. We haven’t run a matched comparison against commercial databases.

We also interrupted 60 writes and storage operations on disposable databases. After each restart we checked the actual facts and the position in the change history. All 60 matched the expected old or new state.

The previous post’s 998 out of 999 referred to the tests counted there. In a separate [1,400-case SPARQL suite](https://github.com/w3c/rdf-tests/tree/d50a26826f57e04c356d5c30f47fc03125d2a370/sparql) we have 1,326 exact passes, nine near matches and 65 failures. That’s eight more exact passes than the earlier run of the same 1,400. One apparent regression was our test harness trying to read a graph as a result table. We corrected it and reran that case.

<details>
<summary>What can we send to another process?</summary>

In one Ebonet experiment two local CPU workers split a tiny neural network at a function boundary. The first sent six numbers to the second. All six intermediate values and all four outputs matched an independent rational calculation exactly. We chose the cut. The layers ran in sequence. For 48 bytes of numbers we moved 1,258 bytes including framing, forwarding, control traffic and the result. Calling that a speedup would take some nerve.

The same distinction applies to [events](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/docs/reactive.md). A transport acknowledgement tells you something arrived. It can’t tell you whether a computation accepted it. The new [HTTP](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/packages/http), [JSON Schema](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/packages/json-schema) and [model-call](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/packages/llm) packages let us keep preparing a request, sending it and checking the answer separate.

</details>

<details>
<summary>What else changed since the parser post?</summary>

The database moved out of Ebo into Ebonest. The SPARQL planner itself is written in Ebo. The runtime can now compile more calls through functions passed as values, including `map`, and do more work on small exact fractions in machine code. Large blocks of graph facts can be parsed on several cores. The command line can pick an execution device automatically.

One performance experiment doubles as a cautionary tale about learning. We taught a selector when to try a different query plan. Summing median query times across the held groups gave 268.75 ms for the old policy and 250.50 ms for the learned policy. What did it learn? Always use the direct path. The fixed direct policy also took 250.50 ms.

The current [Ebo source](https://github.com/lyxsus/ebo) uses the [MIT + NO CLAUDE License (MITNC-1.0)](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/LICENSE).

</details>

### What should the interface learn?

Today an Ebo program can take a typed question and a set of RDF records and compose alternatives from tables, charts, relationships, filters and source bindings. A decoder checks the plan. A browser renders it. When a chart leaves out a required field, the plan can include a table alongside it.

We measured five held tasks. All the designs completed them. Counting clicks, searches, records scanned and scrolling under a fixed formula, record cards cost 43.85 units. Choosing from development feedback cost 15.20. A competent deterministic rule also cost 15.20. I’d keep the simple rule in every subsequent comparison. These are scripted costs. We haven’t measured how people feel about using the designs.

One actual correction was delightfully unambiguous. A chessboard should have square squares. We fixed the CSS and checked every frame of the two endgame replays at five viewport sizes. That was a human-directed fix. I’d like the system to learn enough from that one correction to keep the next board square too.

Our target is a live projection of several connected graphs. A fact changes. We find the visible occurrences that depend on it, update those and preserve everything else, including the field you’re typing in. A click carries an intent back the other way. Ebo already has [incremental subscriptions](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/docs/reactive.md), and Eboscope can patch some live updates. General reconciliation across representations is still a design.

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

A visual critic could propose a small edit after comparing real renderings. Independent checks would test source fidelity, geometry, accessibility, interaction and cost. A pretty chart that drops an inconvenient record should lose. We’d train a cheaper critic and composer on the changes and outcomes, failures included. That loop hasn’t been demonstrated yet.

## What would convince me?

So far I’ve used the word “check” rather freely. An independent simulator can tell us that the recorded queen move was legal. A second implementation can confirm a numerical result. A theorem can establish a property for every input that meets its assumptions. These are different promises.

In Ebo’s [Lean work](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/lean), the strict audit checks that the theorems depend only on three permitted standard axioms. An unfinished proof doesn’t get a pass. In [an earlier run](https://github.com/lyxsus/ebo/actions/runs/52019224716) the proof build and axiom audit passed, and the subsequent comparison of example cases with Ebo failed. We’ve paused the Lean workflow on GitHub Actions. Full agreement remains an open question. I want the theorem. I also want to know if I’m running the thing I proved it about.

The question I care most about is whether the system can improve at deciding **how to investigate the next problem**.

We tried it. A small model learned from 110 earlier observation contexts to estimate how many hypotheses a proposed observation would eliminate. Its training loss fell from 0.0378 to 0.0307. On 36 new groups every strategy identified 18 cases, ruled out the supplied family in three and left fifteen open. The learned policy spent 83 credits. Its predecessor spent 83. A simple greedy rule spent 79. An exact planner spent 78.

So the predictor improved. The investigator didn’t.

Here’s the experiment I want next. Freeze the representations and the skills. Give the old investigator, the new one and the strongest planner the same observations at the same prices. Give them a new family of problems. Let each decide when to look again, when to challenge an assumption and when to stop. Count correct decisions, confident mistakes, refusals and cost. Then go back and check that the old skills still work.

I’d be very interested in a machine that reliably improves on its own previous attempt, even if its world is still embarrassingly small. I’d be more interested if we could point to the experience that made the difference and use it somewhere else.

Back on the chessboard, we know why the queen went to c2. We know which part of the program established that g1 was the only escape. We know which part had never heard of a queen.

What I’d like to know next is whether, faced with a game we haven’t thought of, the machine will have the good sense to ask whether it has seen **all** the replies.
