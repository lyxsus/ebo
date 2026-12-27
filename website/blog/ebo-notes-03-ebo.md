---
title: What should a machine keep after it’s solved a problem?
date: 2026-12-27
summary: Why Ebobo needs a language in which a program can inspect, change and run another program. Two small examples in Ebo.
---

I’d like to give a machine a technical paper, ask it to work out how to do something described there, and then take the paper away.

A week later I’d give it a different problem. I wouldn’t tell it which paper to look for. I might not even know that the two problems had anything in common.

What, exactly, should it have kept?

That’s the question behind **Ebobo**, the learning system I’m working on. I’ve spent the last two weekends on this side project. It’s grown to include a programming language, a database, distributed execution experiments and a rather interesting problem with user interfaces.

A calculator is a good example. It’s easy to keep the answer 7/3. It’s a little more useful to keep the calculation. If I change the definition of the denominator, I’d quite like to know which of the answers I’ve already given you are now wrong.

## What would it take to close the loop?

Suppose a crate won’t move. The floor could be blocked. The crate could be attached to another one. Perhaps our picture of the world is wrong and what we’ve identified as two crates is a single object. Training a better predictor on the wrong objects is a perfectly good way to spend a lot of money.

I want Ebobo to keep those explanations, find a move that distinguishes them, try it and compare what happened with what it predicted. If the experiment changes its mind, I’d like to know why. If it learns a useful operation, I’d like the next investigation to start with it.

```graph Ebobo chooses a test. The result can change the hypothesis or become evidence for a reusable skill. Dashed arrows show the proposed general roles of Eboscope and Ebonet.
digraph {
  graph [nodesep=0.25 ranksep=0.32]
  node [margin="0.1,0.08" fontsize=13]
  edge [fontsize=11]
  view [label="Eboscope\nInspect and act" group=left]
  task [label="Goal and\nobservations" group=core]
  learn [label="Ebobo\nChoose a test" class="strong" group=core]
  run [label="Ebo\nRun it" group=core]
  net [label="Ebonet\nPlace the work" group=left]
  check [label="Check the\nprediction" group=core]
  store [label="Ebonest\nKeep evidence\nand skills" class="strong" group=core]
  {rank=same; view; task}
  {rank=same; net; run}
  view -> task [style=dashed dir=both]
  view -> net [style=invis weight=25]
  task -> learn [weight=15]
  learn -> run [weight=15 class="strong"]
  net -> run [dir=both style=dashed weight=20]
  run -> check [weight=15 class="strong"]
  check -> store [weight=15]
  check:e -> learn:e [label="revise" constraint=false]
  store:w -> net:s [style=invis constraint=false]
  store:e -> learn:ne [label="reuse" constraint=false class="strong"]
}
```

For Ebobo to change a program, the program itself has to be something it can compute with. That’s **Ebo**. For the change to survive the process that made it, we need a database that keeps the executable, its meaning and its evidence together. That’s **Ebonest**.

Once the computation is explicit, which parts could run on another device? Which parts should change on my screen when one fact changes? The first question led to **Ebonet**, the second to **Eboscope**.

This is a drawing of the system I want. We’ve tested parts of the loop together. Some of the connections are still ours to make.

The [Ebo source](https://github.com/lyxsus/ebo) and the two examples below are public. I use AI assistance for all the code.

## Why a language?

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

**Ebo** is a graph-native language. In RDF a statement relates a subject to an object through a named property. You can write “this move led to that board,” “this prediction used that model,” and “this test rejected that prediction” in the same form. Now you can ask which predictions depended on the model you’ve just found a bug in.

That gets you as far as a very useful database. I also want to be able to ask the program what it did, change part of it and run the result.

In the [reflection example](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/integration/reflection), an optimizer proposes a sequence of steps, including eliminating the addition of zero. A separate process can check the certificate against the original source and the requested binding without running the optimizer again. It gets 16. Even changing the formatting means rebuilding the certificate, because this particular check binds to the source bytes.

### Can I change a program with a program?

[Last time](blog-ebo-reads-itself.html) we let you change Ebo’s parser. Now try changing a program while keeping the old one alive.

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

We’ve changed a program without destroying the original. What would make a change worth keeping?

Now put a neural operator in the graph. It takes a neighbourhood of squares and estimates whether a crate will move. A symbolic search uses the estimate to construct a route. A simulator tries the route. If step seven fails, we can inspect the input at step seven, substitute an exact rule for the neural operator and run the same search again.

Did the operator get it wrong? Did we pass it a bad representation? Did the planner use a valid prediction outside the conditions under which we’d checked it?

That’s what I mean by **white-box neurosemantic computation**. In Ebo the graph operations, symbolic rules and tensor computations can be parts of one program. The white-box part is the ability to follow the dependencies and intervene. The individual weights are as inscrutable as ever.

## Can I interrupt a training run?

If I stop training after the second update and give you the weights, can you perform the third? An optimizer like AdamW also keeps running estimates from earlier updates. Throw those away and you’re running another experiment.

```graph A controlled training check. The lower path crossed a process boundary. We compared the results after the remaining two updates.
digraph {
 a [label="Updates 1 and 2"]; b [label="Continue"]; c [label="1,205-byte checkpoint"]; d [label="New process"]; e [label="Updates 3 and 4"]; f [label="Updates 3 and 4"]; g [label="Compare bits" class="strong"]
 a -> b -> e -> g; a -> c -> d -> f -> g
}
```

In a small selective state-space model we saved a 1,205-byte midpoint. A fresh process read it and performed only the last two updates. All six restart comparisons matched bit for bit after a correction to floating-point handling. In a related test we fed 48 short observation histories into the model, either in full or one step at a time, and checked the resulting state. That tells me we can carry the computation across a boundary. I still need a separate experiment to find out if it learned a useful policy.

## What else can we ask the program?

The database moved out of Ebo into Ebonest. The SPARQL planner itself is written in Ebo. The runtime can now compile more calls through functions passed as values, including `map`, and do more work on small exact fractions in machine code. Large blocks of graph facts can be parsed on several cores. The command line can pick an execution device automatically.

One performance experiment doubles as a cautionary tale about learning. We taught a selector when to try a different query plan. Summing median query times across the held groups gave 268.75 ms for the old policy and 250.50 ms for the learned policy. What did it learn? Always use the direct path. The fixed direct policy also took 250.50 ms.

The new [HTTP](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/packages/http), [JSON Schema](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/packages/json-schema) and [model-call](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/packages/llm) packages separate preparing a request, sending it and checking the answer.

For example, I can check a proposed operation against a schema, run it, and check the answer against an independent calculation. The first check can pass when the last one fails. In a small local model test we forced a choice from four labels. We got 20 valid answers out of 20. Five were correct.

## What did we prove?

So far I’ve used the word “check” rather freely. An independent simulator can tell us that a recorded push moved the right crate. A second implementation can confirm a numerical result. A theorem can establish a property for every input that meets its assumptions. These are different promises.

In Ebo’s [Lean work](https://github.com/lyxsus/ebo/tree/985847b7e98b1ce36973e511f85960ed9a69b96c/lean), the strict audit checks that the theorems depend only on three permitted standard axioms. An unfinished proof doesn’t get a pass. In [an earlier run](https://github.com/lyxsus/ebo/actions/runs/52019224716) the proof build and axiom audit passed, and the subsequent comparison of example cases with Ebo failed. We’ve paused the Lean workflow on GitHub Actions. Full agreement remains an open question. I want the theorem. I also want to know if I’m running the thing I proved it about.

The current [Ebo source](https://github.com/lyxsus/ebo) uses the [MIT + NO CLAUDE License (MITNC-1.0)](https://github.com/lyxsus/ebo/blob/985847b7e98b1ce36973e511f85960ed9a69b96c/LICENSE).

In the second program above I changed one character in a function called twice. I can tell you exactly which call changed and by how much. I’d like the same answer when the thing we replace is a model, a parser or an entire investigation.

---

[Ebo research notes](blog-ebo-notes.html) · 3 of 10

[← Why did the database make 960,000 pairs?](blog-ebo-notes-02-ebonest.html)

[It fixed 28 mistakes. Which four did it introduce? →](blog-ebo-notes-04-repair.html)

*All code is AI-assisted. [Ebo](https://github.com/lyxsus/ebo) is public. The detailed experiment records are internal.*
