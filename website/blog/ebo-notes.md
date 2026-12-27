---
title: What happens to the calculator when you correct the paper?
date: 2026-12-27
summary: Start here for ten Ebo research notes. Follow one edit through Ebobo, Ebo, Ebonest, Ebonet and Eboscope, from a printed equation to a result you can challenge.
---

I’d like to give a machine a paper and ask it to build me a calculator. I’d also like to know what happens to the calculator when somebody corrects the paper.

The second request has turned out to be surprisingly expensive.

Take an example from a report on wells. The depth to water was 97 feet when pumping began. It’s now 100 feet. Divide a pumping rate of seven gallons a minute by the difference and you get a specific capacity of 7/3 gallons a minute per foot.

Now change 100 to 97.

The arithmetic is easy. The program has to refuse to divide by zero. What about the 7/3 that’s already on the screen? What happens if a perfectly correct answer to the first question arrives *after* the refusal? And if you used the value in another calculation, how do you find it?

## Follow one edit

I’m building **Ebobo** to learn how to do things, work out what it got wrong and use the result of one investigation in the next. Over the last two weekends this side project has acquired a few moving parts. Here’s how they fit together.

```graph A proposed round trip. The solid path shows how a document can produce a working calculator. Dashed paths show where I want a new observation or a previously acquired skill to change the investigation.
digraph {
  graph [ranksep=0.33 nodesep=0.17]
  node [fontsize=13 margin="0.09,0.06"]
  edge [fontsize=11]
  read [label="Paper and question"]
  ask [label="Ebobo · Apprentice\nChoose what to inspect" class="strong"]
  graphcode [label="Ebo\nBuild and run a program"]
  check [label="Check against examples"]
  view [label="Eboscope\nShow the result and its source" class="strong"]
  keep [label="Ebonest\nVersion the skill"]
  place [label="Ebonet\nChoose a worker"]
  read -> ask -> graphcode -> check -> view
  {rank=same; place; graphcode}
  place -> graphcode [style=dashed dir=both]
  check -> keep [style=dashed]
  keep -> ask [style=dashed label="reuse" constraint=false]
  view -> ask [style=dashed label="new question" constraint=false]
}
```

**Apprentice** is where Ebobo investigates a document. It can propose an interpretation, ask for a different view of a page and try to turn evidence into a typed operation. In the well experiment we supplied a grammar that could connect a subtraction to a division. It had to recover which measurements went where. It found two equations, connected them through drawdown and generated the program that ran behind the calculator.

I want to be able to change that program with another program. In **Ebo**, the data and the program can both be graphs. A learned operator can propose a rule, a symbolic procedure can test it, and the evidence that rejected it can be queried later. That’s what I mean by *white-box neurosemantic computation*. I can inspect the parts, their connections and their effects. Reading a weight still tells me very little.

If I change the *definition* of drawdown, the previous calculation has to remain explainable. **Ebonest** keeps graphs, versions and the evidence for executable skills. In a separate experiment a fresh process retrieved an earlier temperature conversion and combined it with a second source. Take that first operation away and it declined all 78 valid requests. Put it back and all 78 were exact.

Change just the *input* and there’s no reason to replace the program. **Eboscope** projects the calculation into an interface. In the tested calculator, edits called the generated Ebo program. A late response couldn’t overwrite a newer one. More generally, I want the interface itself to be a graph we can transform, render, criticise and improve by measuring whether the next interaction goes better.

Where should the calculation run? For a subtraction and a division, right here is an excellent place. **Ebonet** is an experiment in deciding when to move work and when to leave it alone. We’ve tested partitioning, messages, retries and late replies with local processes. Transparent execution and exchange across devices is the goal.

These are connected experiments at different stages. We haven’t demonstrated the entire diagram as a single autonomous system.

## Ten ways to test the idea

1. [Can you teach a machine to turn a PDF into a program?](blog-ebo-notes-01-apprentice.html) Start with two invented words and end with a working calculator.
2. [Why did the database make 960,000 pairs?](blog-ebo-notes-02-ebonest.html) Follow one query through a database, then change a fact.
3. [What should a machine keep after it’s solved a problem?](blog-ebo-notes-03-ebo.html) Edit an Ebo program with another program and run both versions.
4. [It fixed 28 mistakes. Which four did it introduce?](blog-ebo-notes-04-repair.html) Look at what got worse after more training.
5. [Why walk nine steps to push a box once?](blog-ebo-notes-05-composition.html) Follow a route through a warehouse and reuse an operation in a different task.
6. [What did the sensor tell you when it said nothing?](blog-ebo-notes-06-inference.html) Try a noisy sensor and decide when to ask for another observation.
7. [When is it cheaper to find out twice?](blog-ebo-notes-07-ebonet.html) Count the cost of acquiring an operation and of sending it elsewhere.
8. [When I sort the table, where does my selection go?](blog-ebo-notes-08-eboscope.html) Disconnect a subscriber, change a fact twice and watch what comes back.
9. [The calculator was off by 180 degrees](blog-ebo-notes-09-sources.html) Follow an ambiguous equation through three sources.
10. [We predicted the next picture. Can we solve the puzzle?](blog-ebo-notes-10-benchmarks.html) Ask which results are eligible to train the next version.

## About the evidence

I use AI assistance for all the code. The [Ebo source](https://github.com/lyxsus/ebo) and the examples you can run here are public. The broader experimental records are still internal. The interactive figures let you explore recorded cases and worked examples. They don’t launch new experiments.

One way to read these notes is to look for the control that makes the result least impressive. A fixed parser. A cache. A hand-written rule. If it works just as well, I’d like to find out now. I’m going to have to maintain whatever wins.
