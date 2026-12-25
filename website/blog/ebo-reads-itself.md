---
title: Ebo reads itself
date: 2026-12-25
summary: Ebo's parser is now an Ebo program. This page has a copy that you can change, and you can watch the language change with it.
---

Until this week, a parser written in Rust turned Ebo's source into programs. We deleted it. The parser is now [an Ebo program](crates/ebo-runtime/src/lang/parser.ebo) of 1,200 lines, and it reads every Ebo program there is, including itself.

That makes the language something you can change with the language. This page holds a copy of the parser. Go ahead and break it.

## One row decides

What is `2 + 3 * 4`? It is 14, because everyone agrees that `*` goes first. In a parser, that agreement is one row of a table. Drag `* / @` below `+ -`.

<!--grammar:rank-->

The answer is now 20, and nothing about arithmetic changed. The two rows traded their numbers, so the text is grouped another way. These are the rows in the parser, without the names we gave them above.

```text
k == "Compare" | k == "In" => [6, 7];
k == "Range" => [7, 8];
k == "Plus" | k == "Minus" => [8, 9];
k == "Star" | k == "Slash" | k == "At" => [9, 10];
k == "Caret" => [11, 10];
```

Each operator has a pull to its left and to its right, and the stronger pull wins the number in between. In `10 - 4 - 3`, the second minus pulls on the 4 with 8 and the first one holds it with 9, so the first goes first. `^` has its numbers the other way around, so `2 ^ 3 ^ 2` starts at the right.

## Add your own operator

Many languages let you write `x |> f` for `f(x)`, so that steps read in the order they happen. Ebo doesn't have it. It takes three lines to add it: one so that the lexer sees the symbol, one that names it, and one that ranks it.

<!--grammar:operator-->

A last line says what the operator means, by writing the program as ordinary Ebo. Pick `%` for the remainder of a division, which Ebo also lacks, or make up a symbol of your own.

This is a small thing to do because the parser is a small thing to run. It takes a text and returns a tree, like any function. Reading a program with your copy takes about a tenth of a second here.

## Can it still read itself?

Now point the changed parser at its own source. Moving `*` below `+` does no harm, because the parser never mixes the two. Try `&` above `==`.

<!--grammar:self-->

The parser is full of lines like `k == "Equal" & depth == 0`. Your copy starts with `"Equal" & depth`, and nothing that follows makes sense. You have made a language that its own parser isn't written in.

The third button is worse. With `+` below `==`, there is no error at all. The parser reads its source from start to end and understands something else.

There is a way out, and it is older than any of this. The old parser still knows what its source means. So let the old one read it and write out every group with parentheses. Press the button, and any order of the rows reads it correctly. Then the new parser can take over.

## Who reads the reader?

A parser written in Ebo is a text. Something has to read that text before the parser can run, and the something is the parser.

```graph Ebo starts from the saved tree. The dashed arrows are for when we change the parser.
digraph {
  rankdir=LR
  source [label="parser.ebo"]
  tree [label="Saved tree" class="strong"]
  running [label="Running\nparser" class="strong"]
  yours [label="Your program"]
  result [label="Its tree"]
  tree -> running [label="starts" class="strong"]
  yours -> running
  running -> result
  running -> tree [label="writes" style=dashed]
  source -> running [style=dashed]
}
```

Ebo ships with the parser's finished tree, so that it doesn't need a parser to start one. When we change the parser, the old version reads the new source and saves the next tree. A test then has the parser read its own source again. The tree has to come out the same, byte for byte.

We didn't trust the new parser at first either. The Rust one stayed beside it, and both read every Ebo file in the repository, as well as broken pieces of those files. They had to build the same trees and report the same mistakes. Only then did the Rust one go.

## It was slow, then it wasn't

The formatter moved to Ebo as well. On its first day it took about 35 seconds to format 8,000 facts. It now takes about half a second.

Most of that came from making Ebo itself faster, not the formatter. Functions that run often become machine code while the program runs. Numbers stay in registers across calls. Long loops share the processor's cores. A file that hasn't changed isn't parsed again. Nearly all of it speeds up your programs too. If Ebo is too slow for Ebo, we are the first to notice.

The parser had company. The formatter, the SPARQL parser, the SHACL validator, the answers in your editor and most commands are now Ebo programs. The type checker, the linker and the evaluator are still Rust. So is the machinery that made all this fast, and for now it has grown by more than we have deleted.

## Also new

While Ebo learned to read itself, the rest moved too.

- **Conclusions that stay up to date.** The separately maintained RDF database derives facts with the rules of RDFS and most of OWL 2 RL, and keeps them right as you edit. At the time of this article, in a test with 1.8 million facts, deleting one took 12 seconds at first and 70 milliseconds after improvement. Ask `why`, and it follows a conclusion back to the facts you stated.
- **A database you can rely on.** It passes 998 of the 999 W3C tests that we counted last time. We cut the simulated power 132 times while it was writing, and no confirmed change was lost. It is also a library for Rust and C.
- **Your GPU, in the browser.** The [Playground](playground.html) can run a numeric function on your graphics card with WebGPU. It compares every answer with the virtual machine.
- **Any program in Lean.** [`ebo proof lean`](lean/README.md) writes a program as a Lean file, with a certificate that it matches the source. Lean then proves the results it has definitions for and says which ones it can't.
- **A language for models.** Ebo has a [grammar](docs/ebo.gbnf) that keeps a language model to programs that parse, errors that suggest the right name, and `ebo edit`, which changes one definition at a time.

## Keep your language

The copy on this page is the real parser, and you can run it at home. Put [lexer.ebo](crates/ebo-runtime/src/lang/lexer.ebo) and [parser.ebo](crates/ebo-runtime/src/lang/parser.ebo) beside [these four short programs](website/blog/reads-itself), change what you like, and run `ebo run tree.ebo`.

A language usually has one parser, and you take it as it comes. When the parser is a program in the language, it is one more thing you can edit.
