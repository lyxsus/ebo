---
title: Introducing Ebo
date: 2026-12-23
summary: One small language for facts, logic, programs and neural networks. A tour of the ideas behind it, with programs you can run on the page.
---

Ebo is a source-available language where a database query, a logical rule and a neural network are written the same way and run together. Ask it a question, and it can also tell you *why.*

<figure class="overture breakout" aria-label="The same operator in a database query, a count and a neural network">
<div><small>A database query</small><code>grandparent = parent</code><b>@</b><code>parent</code></div>
<div><small>A count of paths</small><code>paths = wrote</code><b>@</b><code>about</code></div>
<div><small>A neural layer</small><code>layer(W) = relu(A</code><b>@</b><code>X @ W)</code></div>
</figure>

The first line finds grandparents in a graph by following one `parent` link and then another. The second counts the ways two things are connected. The third is a layer of a neural network that learns from a graph. Usually these live in three systems, in three languages. In Ebo they fit in one file, and `@` does the same job in each. It joins two things on what they share.

Databases, logic, compilers and neural networks keep reinventing a handful of operations under different names. Ebo puts those operations in one language, and the walls between the systems come down. We are building it to write databases, interfaces that build themselves, and software that learns by asking good questions.

Here is a tour of the ideas. Programs with a **Run** button run in your browser.

## One join, four answers

Ada wrote the notes and the paper on the engine. Bo worked on the engine too, and drew the atlas.

```graph Who wrote what, and what it is about.
digraph {
  rankdir=LR
  ada [class="strong"]
  bo
  logic [class="strong"]
  ada -> notes [label="wrote" class="strong"]
  ada -> engine [label="wrote" class="strong"]
  bo -> engine [label="wrote"]
  bo -> atlas [label="wrote"]
  notes -> logic [label="about" class="strong"]
  engine -> logic [label="about" class="strong"]
  engine -> machines [label="about"]
  atlas -> maps [label="about"]
}
```

How is each person connected to each topic? Every path goes through a paper, so we join `wrote` and `about` on the papers. What we learn depends on how we add up the paths.

<figure class="algebras breakout">
<div>
<h3>Whether</h3>
<p>Add with <em>or</em>, multiply with <em>and</em></p>
<code>whether = wrote @ about</code>
<table><thead><tr><th></th><th>logic</th><th>machines</th><th>maps</th></tr></thead><tbody><tr><th>ada</th><td class="on">yes</td><td>yes</td><td>no</td></tr><tr><th>bo</th><td>yes</td><td>yes</td><td>yes</td></tr></tbody></table>
</div>
<div>
<h3>How many</h3>
<p>Add and multiply whole numbers</p>
<code>howMany = asNat(wrote) @ asNat(about)</code>
<table><thead><tr><th></th><th>logic</th><th>machines</th><th>maps</th></tr></thead><tbody><tr><th>ada</th><td class="on">2</td><td>1</td><td>0</td></tr><tr><th>bo</th><td>1</td><td>1</td><td>1</td></tr></tbody></table>
</div>
<div>
<h3>Which ones</h3>
<p>Collect the evidence for each path</p>
<code>which = contract(wrote, about, Provenance)</code>
<table><thead><tr><th></th><th>logic</th><th>machines</th><th>maps</th></tr></thead><tbody><tr><th>ada</th><td class="on">notes, engine</td><td>engine</td><td>none</td></tr><tr><th>bo</th><td>engine</td><td>engine</td><td>atlas</td></tr></tbody></table>
</div>
<div>
<h3>How strongly</h3>
<p>Real numbers, then learned weights</p>
<code>layer(W) = relu(A @ X @ W)</code>
<table><thead><tr><th></th><th>first feature</th><th>second feature</th></tr></thead><tbody><tr><th>ada</th><td class="on">1.25</td><td class="on">0.50</td></tr><tr><th>bo</th><td>0.25</td><td>1.25</td></tr></tbody></table>
</div>
<figcaption>The same join in four algebras. Follow the highlighted cells to see what each one says about Ada and logic.</figcaption>
</figure>

With true and false you learn whether a path exists. With whole numbers, how many there are. With evidence, which ones. With real numbers and a table of weights, the join becomes a neural layer, and it has a derivative. Here is the whole program, where `slope` says how to change each weight.

```ebo
...std::prelude.
...std::rdf::prelude.
...std::tensor::prelude.
...std::nn::prelude.
{ gradient } = std::diff.
{ square } = std::math.
:: = <https://example.org/>.

library = snapshot(graph {
    ada { wrote notes, engine }.
    bo { wrote engine, atlas }.
    notes about logic.
    engine { about logic, machines }.
    atlas about maps.
}).
papers = [::notes, ::engine, ::atlas].
wrote = incidence(library, ::wrote, [::ada, ::bo], papers).
about = incidence(library, ::about, papers, [::logic, ::machines, ::maps]).

# One join, and three ways to add up the paths.
whether = wrote @ about.
howMany = asNat(wrote) @ asNat(about).
which = contract(wrote, about, Provenance).

# The same join as a layer of a neural network.
A = tensor("Float32", values(asNat(wrote))).
X = tensor("Float32", values(asNat(about))).
W = tensor("Float32", [[0.5, -0.25], [0.25, 1], [-0.5, 0.5]]).
layer(W) = relu(A @ X @ W).
strength = layer(W).
slope = gradient(W => sum(square(layer(W))), W).
```

Mathematicians call these systems of adding and multiplying [semirings](https://en.wikipedia.org/wiki/Semiring), and database theory has [used them to explain answers](https://doi.org/10.1145/1265530.1265535) for years. Ebo makes them the foundation of a whole language.

## Every answer has a reason

Ada is connected to logic. Ask why, and you get both paths.

```ebo
...std::rdf::prelude.
:: = <https://example.org/>.
library = graph {
    ada { wrote notes, engine }.
    bo { wrote engine, atlas }.
    notes about logic.
    engine { about logic, machines }.
    atlas about maps.
}.
rows = match(library, pattern(?who, ?topic) {
    ?who wrote ?paper.
    ?paper about ?topic.
}).
why(rows, who: ::ada, topic: ::logic).
```

Take away the notes and the answer stays the same, but the reason changes. A system that only compares answers would say that nothing happened.

A reason is only worth something if someone else can check it. `ebo proof issue` writes it down as a certificate. This is the whole proof for one of the two paths.

```proof
0  fact    ada wrote notes
1  fact    notes about logic
2  rule    the pattern matches 0 and 1
3  rule    so the answer has a row for ada and logic
```

A separate checker replays those steps against your data and never repeats the search. When we changed one fact, it refused the old certificate. [The kernel](crates/ebo-kernel/src/lib.rs) that judges each step is 190 lines of Rust. We also modeled it in Lean and [proved the model sound](lean/README.md), so when the model accepts a proof, the conclusion follows from the facts and rules.

## Everything is made of the same stuff

So far the graph held data. It can also hold the proof you just saw, and the program itself.

<div class="triptych breakout">

```graph A fact
digraph {
  bo -> atlas [label="   wrote"]
  atlas -> maps [label="   about"]
}
```

```graph A proof
digraph {
  row [label="bo, maps" class="strong"]
  a [label="bo wrote atlas"]
  b [label="atlas about maps"]
  row -> a [label="   because"]
  row -> b [label="   because"]
}
```

```graph A program
digraph {
  add [label="+" class="strong"]
  mul [label="×"]
  p [label="price"]
  c [label="count"]
  t [label="2"]
  add -> mul
  add -> t
  mul -> p
  mul -> c
}
```

</div>

One query language reads all three. This program asks who wrote about what, then asks the proof which facts it used, then asks another program which numbers it contains.

```ebo
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
:: = <https://example.org/>.
rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
code:: = <urn:ebo:syntax:>.

# Ask the data.
library = graph {
    ada wrote notes.
    bo wrote atlas.
    atlas about maps.
}.
rows = match(library, pattern(?who, ?topic) {
    ?who wrote ?paper.
    ?paper about ?topic.
}).

# Ask the proof.
proof = reflect(why(rows)).
used = match(proof, pattern(?fact) { ?step rdf::reifies ?fact. }).

# Ask a program.
program = reflect(parseSource("price = 4. count = 3. price * count + 2.")).
numbers = match(program, pattern(?number) {
    ?node { code::kind code::Integer; code::value ?number }.
}).
```

When data, proofs and programs share one shape, many tools stop being special. An explanation is a query over a proof. A linter is a query over a program. [An optimizer](examples/logic/optimizer.ebo) reads a program as a graph and writes back a simpler one.

A compiler can be a set of rules. [Ours for small expressions](verified-compiler.html) is written in Ebo. For its example it emits nine instructions and a 31-step proof that they match the source.

## Same answer, different program

When can you replace one computation with another? When nobody who depends on it can tell the difference. That sounds obvious, and it is easy to get wrong.

To shrink a neural network, you can round its weights to 4-bit integers. Rounding is flat almost everywhere, so its derivative is zero and training has nothing to follow. The usual trick is to pretend, on the way back, that the rounding wasn't there. In Ebo you have to say which rule you mean.

```ebo
...std::prelude.
...std::types::{Int4, Int64}.
...std::nn::prelude.
{ gradient } = std::diff.
inputs = Float64[[-2, -1], [-1, -2], [1, 2], [2, 1]].
labels = Int64[0, 0, 1, 1].
start = Float64[[0.75, 0.32], [-0.23, -0.92]].
train(rule) = {
    rounded(w) = fakeQuantize(w, Int4, backward: rule).
    loss(w) = crossEntropy(linear(inputs, rounded(w)), labels).
    step(s, i) = adamw(s, gradient(loss, s::params)).
    after(n) = loss(iterate(adamw(start, rate: 0.1), n, step)::params).
    map(after, arange(25))
}.
passes = train("straightThrough").
stops = train("zero").
```

```chart Training loss on four points. Both networks start with the same weights and make the same predictions.
{
  "data": {"url": "training.csv"},
  "mark": {"type": "line", "point": true},
  "encoding": {
    "x": {"field": "update", "type": "quantitative", "axis": {"title": "Updates", "grid": false, "tickCount": 6}},
    "y": {"field": "loss", "type": "quantitative", "axis": {"title": "Loss", "tickCount": 4}},
    "color": {"field": "backward rule", "type": "nominal", "title": "Backward rule"}
  }
}
```

Both networks give the same answers at the start. One learns and the other never will. A test that compares predictions would call them equal.

So in Ebo, equal always means equal *for someone*. It might be the reader of the answer, the auditor who needs the reason, the optimizer that needs the gradient, or whoever edits the data next. Before a compiler swaps one program for another, it has to know who is watching.

## One source, many machines

The virtual machine defines what a program means. Every faster route has to give the same result.

```graph The routes from Ebo source to a machine. The outlined box is the reference that the others are compared with.
digraph {
  rankdir=TB
  ebo [label="Ebo source"]
  vm [label="Virtual\nmachine" class="strong"]
  fn [label="Numeric\nfunctions"]
  join [label="Joins"]
  cpu [label="CPU\nmachine code"]
  metal [label="Apple GPU\nMetal"]
  xla [label="XLA\nCPU, NVIDIA GPU, TPU"]
  ebo -> vm
  ebo -> fn
  ebo -> join
  fn -> cpu
  fn -> metal
  join -> metal
  join -> xla
}
```

Take a function that lets a score fade with age.

```ebo
{ Float32, Int } = std::prelude.
fade(score: Float32, days: Int): Float32 =
    score * 30 / (30 + Float32(days)).
today = fade(Float32(0.8), 0).
nextMonth = fade(Float32(0.8), 30).
```

**On a CPU**, Ebo notices which numeric functions a program calls often and turns them into machine code while it runs. We compared `fade` with the virtual machine on 512 difficult inputs, and every result had the same bits or the same error.

**On an Apple GPU**, the same function becomes a Metal kernel that scores up to four million rows in one go. This is the calculation Ebo writes for it, with readable names put back in.

```metal
return divide(multiply(score, 30.0, bad),
              add(30.0, single_of(days, bad), bad), bad);
```

The `bad` flag is the interesting part. If the GPU can't compute a row exactly as the virtual machine would, it says so, and the virtual machine does that row instead. A fast route may decline. It may not guess.

**For NVIDIA GPUs and Google TPUs**, Ebo hands the join from the start of this article to XLA, the compiler behind JAX. The whole join becomes a single operation, shortened here.

```stablehlo
stablehlo.dot_general %wrote, %about, contracting_dims = [1] x [0]
```

When the result comes back from a device, Ebo checks it without repeating the work. It multiplies both sides by a random vector, which is far cheaper than another matrix product. A wrong result slips through less than once in a billion billion times.

That check is what lets us add machines freely. A new device can be fast, strange and untrusted, and the answer still has to be right. Whole language models take the same path, with [GPT-2 and Qwen3](transformers.html) written as ordinary Ebo programs.

## Programs that find programs

If a compiler knows what you want to find out, it can look for a cheaper way to find it out.

[This rule](integration/platform/m53.ebo) decides whether someone can review a paper. It depends on eight facts, and the obvious program reads all eight. Ebo worked out which one to ask for first, and what to ask next after each reply. If it can ask one fact at a time, it needs two on average, and it always reaches the same decision. It checked all 256 cases.

```chart Facts read on average to reach the same decision. More rounds mean that each question can depend on earlier replies.
{
  "height": 220,
  "data": {
    "values": [
      {"rounds": 1, "facts read": 8},
      {"rounds": 2, "facts read": 3.5},
      {"rounds": 3, "facts read": 2.63},
      {"rounds": 4, "facts read": 2.25},
      {"rounds": 5, "facts read": 2.13},
      {"rounds": 6, "facts read": 2.06},
      {"rounds": 7, "facts read": 2.05},
      {"rounds": 8, "facts read": 2.04}
    ]
  },
  "encoding": {
    "x": {"field": "rounds", "type": "ordinal", "axis": {"title": "Rounds of questions", "labelAngle": 0}},
    "y": {"field": "facts read", "type": "quantitative", "axis": null}
  },
  "layer": [
    {"mark": {"type": "bar", "size": 26}},
    {"mark": {"type": "text", "baseline": "bottom", "dy": -6}, "encoding": {"text": {"field": "facts read"}}}
  ]
}
```

It can go further. We gave Ebo [a ledger](integration/platform/anonymous.ebo) with four buttons and didn't say what they do, only that it has at most four states. After each run it could ask one question of a graph: is there a loan? After 1,109 experiments it had worked out how the ledger behaves and built this circuit, which does the same thing.

```graph Seven logic gates that Ebo found. The inputs are two bits for the current state and two for the button.
digraph {
  rankdir=TB
  node [shape=circle margin="0.02" width=0.5]
  s0 [label="state" shape=box margin="0.18,0.1"]
  s1 [label="state" shape=box margin="0.18,0.1"]
  a0 [label="button" shape=box margin="0.18,0.1"]
  a1 [label="button" shape=box margin="0.18,0.1"]
  g1 [label="xor"]
  g2 [label="and"]
  g3 [label="xor"]
  g4 [label="and"]
  g5 [label="xor"]
  g6 [label="xor"]
  g7 [label="or"]
  n0 [label="next state" shape=box margin="0.18,0.1"]
  n1 [label="next state" shape=box margin="0.18,0.1"]
  y [label="a loan?" shape=box margin="0.18,0.1" class="strong"]
  s0 -> g1
  a1 -> g1
  a0 -> g2
  g1 -> g2
  s0 -> g3
  g2 -> g3
  g3 -> n0
  s1 -> g4
  a0 -> g4
  a1 -> g5
  g4 -> g5
  s0 -> g6
  g5 -> g6
  g6 -> n1
  s0 -> g7
  s1 -> g7
  g7 -> y
}
```

A question about a graph went in, and a circuit came out. That is the compiler we are building, in miniature. You say what you want to know, and it finds the machine that answers.

## A small core

Ebo is designed so that Rust does little and Ebo does a lot. This is where the lines are today, drawn to scale.

<figure class="scale breakout">
<div class="squares">
<div style="--side: 243.0"><i></i><b>Runtime</b><span>59,046</span></div>
<div style="--side: 149.5"><i></i><b>Command line and servers</b><span>22,353</span></div>
<div style="--side: 64.2"><i></i><b>Modules</b><span>4,120</span></div>
<div style="--side: 63.0"><i></i><b>Data and other</b><span>3,968</span></div>
<div style="--side: 43.1"><i></i><b>Editor support</b><span>1,859</span></div>
<div style="--side: 39.8"><i></i><b>Parser</b><span>1,588</span></div>
<div style="--side: 25.6"><i></i><b>Code checker</b><span>655</span></div>
<div style="--side: 13.8" class="core"><i></i><b>Proof kernel</b><span>190</span></div>
</div>
<figcaption>Lines of Rust in Ebo, without comments and blank lines. The area of each square matches its number.</figcaption>
</figure>

The smallest square is the one that matters most. Those 190 lines judge every proof, and they will stay that small. Everything else is on its way into Ebo, starting with the database. In the end, Rust keeps the kernel and the drivers, and the language builds the rest of itself.

## What we are building with it

<div class="goals breakout">

<section>

### Databases that are just programs

At the time of this article, the RDF database kept its store and query engine in about 2,000 lines of Ebo, answered SPARQL over HTTP, and reported passing more than 95% of the 999 W3C tests for SPARQL 1.0 and 1.1 queries and updates. The database implementation is now maintained separately from the Ebo language project. The engine could be changed without rebuilding anything. Next come databases shaped to your own kind of data, whose conclusions stay up to date as the facts change.

</section>

<section>

### Software that learns by investigating

Give it a manual or a set of regulations. It reads them, keeps every interpretation that still fits, and looks for the one fact that tells them apart. What it learns becomes a program that cites its sources, and a tool for learning the next thing. When the evidence runs out, it says so.

</section>

<section>

### Interfaces that build themselves

A program already knows its inputs, their units and which answers it still needs. That is enough to make a form, a terminal prompt or a conversation, and to skip every question that can no longer change the result. It works backwards too. Drag a result to where you think it belongs, and see which change to the rules would put it there.

</section>

<section>

### The rule behind a few examples

People see three examples and guess the rule. Our program searches for the shortest rule that explains them, notices when several still fit, and finds the case that separates them.

</section>

</div>

All four depend on one skill, which is knowing what to ask next. Suppose a rule turns 2 into 4. It could be `x + 2`, `2 * x` or `x * x`. Which number should you try next?

```ebo
...std::prelude.
...std::json.
...std::rdf::prelude.
...std::collections.
rules = [x => x + 2, x => 2 * x, x => x * x].
replies(question) = map(rule => rule(question), rules).
different(question) = count(uniqueKeys(map(toJson, replies(question)))).
table = map(replies, [0, 1, 2, 3]).
separates = map(different, [0, 1, 2, 3]).
```

| Try | `x + 2` | `2 * x` | `x * x` | Different replies |
| --- | --- | --- | --- | --- |
| 0 | 2 | 0 | 0 | 2 |
| 1 | 3 | 2 | 1 | **3** |
| 2 | 4 | 4 | 4 | 1 |
| 3 | 5 | 6 | 9 | **3** |

Trying 2 again teaches you nothing. Trying 1 or 3 settles it. You do this without thinking. We are building software that does it on purpose, across documents, conversations and experiments, and shows how it got there.

The database was the first of these applications and is now maintained separately. The other three illustrate where Ebo is heading.

## The question we want to answer

Can a compiler work out by itself who is watching a computation, and then find a smaller one that nobody can tell apart from it?

If it can, a query plan, a neural network and a proof become three answers to the same request, and the machine picks the cheapest one that keeps every promise. That is what Ebo is for.

## Try it

[Write your first query](intro.html) in the browser with nothing to install, [change a complete program](programs.html), or [install Ebo](install.html). It is an alpha, so the syntax still changes, and the NVIDIA and TPU routes are waiting for their first run on real hardware. The [source](https://github.com/lyxsus/ebo) is on GitHub. Ebo was originally published under MIT; current versions use the [MIT + NO CLAUDE License (MITNC-1.0)](https://github.com/lyxsus/ebo/blob/main/LICENSE).
