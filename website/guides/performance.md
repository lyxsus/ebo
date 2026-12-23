# Keep a program fast and small

Your query worked on ten books and stalls on ten thousand. Most slow Ebo programs have one of a few causes, and each has a simple fix.

## Connect the parts of a pattern

A reader wants books on topics they like. One of these patterns forgets to say that the topics are the same.

```ebo
:: = <urn:library:>.
s = snapshot(graph {
    ada { likes maps, music }.
    bo { likes maps }.
    atlas { about maps }.
    songs { about music }.
}).
apart = pattern(?who, ?book) { ?who likes ?t. ?book about ?u. }.
joined = pattern(?who, ?book) { ?who likes ?t. ?book about ?t. }.
every = match(s, apart).
wanted = match(s, joined).
```

`every` pairs each reader with each book and finds **four rows**. `wanted` finds **three**, because Bo doesn’t like music. The difference is small here. With 1,000 readers and 1,000 books, the first pattern builds a million rows, and most of them answer nothing. Use one variable name in both halves whenever the values have to agree.

## Loop without piling up calls

```ebo
{ if, iterate } = std::prelude.
sumTo(n, total) = if(n == 0, total, sumTo(n - 1, total + n)).
add(total, i) = total + i.
called = sumTo(1000, 0).
repeated = iterate(0, 1001, add).
```

Both give **500500**. In `sumTo` the recursive call is the last thing that happens, so Ebo reuses the same frame for as many steps as it takes. A call with work left to do, such as `n + sumTo(n - 1)`, keeps every caller waiting. Ordinary recursion like that goes tens of thousands of calls deep before it stops with `M008`. In the browser it stops after about 25. [iterate](functions.html#fn-iterate) also takes any number of steps. Press Ctrl+C to stop a loop that never ends, or start it with `ebo inspect limit` to give it a deadline. The editor stops each loop after 100,000 steps.

## Remember answers

A pure function gives the same answer for the same arguments. When a slow one is called again and again with few distinct arguments, let it keep its answers.

```ebo
{ if } = std::prelude.
{ remember } = std::collections.
ways = remember(n => if(n < 2, 1, ways(n - 1) + ways(n - 2))).
answer = ways(15).
```

This gives **987** after 16 calculations. Without [remember](functions.html#fn-remember) it takes 1,973, and each step up adds more than half again. The answers stay in memory as long as the function does, so use it where arguments repeat. Arguments can be exact numbers, text, booleans, names, and lists or tuples of these. An answer that contains a function is computed again each time.

## Compute on a whole array

Both calculations below double some numbers and add them up. The first calls a function for each number. The second multiplies a tensor once.

```ebo
{ map } = std::prelude.
{ arange, toFloat32 } = std::nn.
{ sum } = std::math.
numbers = arange(1000).
one = sum(map(x => x * 2, numbers)).
whole = sum(toFloat32(numbers) * 2).
```

With 100,000 numbers, the list took 0.3 seconds and the tensor 0.02. A Float32 total is rounded. Keep a list when you need exact integers.

Write a longer formula as one expression. Ebo runs `a * b + c` in a single pass, without building an array for `a * b` first. With a million Float32 numbers in each array, that takes about 1 millisecond on the machine below. Multiplying two 1,024 × 1,024 matrices takes about 25. Both use all the processor’s cores and give the same digits on every machine.

## Ask a database for less

`load` reads a whole file each time a program starts. For a larger graph, commit it once and ask for the part you need. These commands assume your data is in `facts.ebo` and a SPARQL question is in `question.rq`.

```sh
target/debug/ebo db commit facts.db 0 facts.ebo
target/debug/ebo db find facts.db s '<urn:p:s7>'
target/debug/ebo db sparql query facts.db 1 question.rq
```

`db find` reads an index and returns the triples about one subject. `db sparql query` runs a whole SPARQL question on the stored data. Use `match` when you want to ask [why](review.html). To give an Ebo function only the matching rows, use [an indexed decision](execution.html#indexed-decisions).

## What we measured

One Linux machine with 4 Intel Xeon cores at 2.3 GHz, 15 GB of memory and no GPU, on 23 December 2026. Release build, each command in a fresh process. Times are the median of two to five runs, except the patch, which ran once. The 100,000 triples describe 50,000 papers with a topic and an author each.

| Work | Time | Peak memory |
| --- | --- | --- |
| Start, print a number and exit | under 0.01 s | under 15 MB |
| One million loop steps without types | 1.4 s | 14 MB |
| The same loop with `Int` on its arguments and result | 6.0 s | 15 MB |
| Read 100,000 triples and export N-Quads | 0.27 s | 66 MB |
| Read them and match 50 papers | 0.3 s | 66 MB |
| Read them and match all 50,000 papers | 0.3 s | 66 MB |
| The same 50,000 rows with SPARQL from a database | 0.6 s | 66 MB |
| Commit 100,000 triples to a new database | 1.3 s | 117 MB |
| Replace one triple in that database | under 0.01 s | under 30 MB |
| Build a million pairs from 1,000 readers and 1,000 books | 0.5 s | 95 MB |
| Put 4,096 keys in a persistent map, one by one | 0.03 s | under 30 MB |
| Append 64,000 items to a list, one by one | 0.23 s | under 30 MB |
| Recurse 10,000 calls deep | 0.17 s | 265 MB |

Your machine will give other numbers, so compare the ratios. Matching is quick here because Ebo stores each name once and builds the evidence for a row only when you ask for it. A type on a function inside a hot loop is checked at every call. Put it on the function that starts the loop instead. A map made with `put` or `drop` shares every unchanged part with the one it came from.

Use a release build for real work. `cargo build --release --locked` puts it in `target/release`. For models, see the [decoder benchmark](decoder-benchmark.html) on an Apple M2 Pro.

## Set a memory limit

Ebo stops with `M009` when a program outgrows its limit, which starts at three quarters of the machine’s memory. Set a smaller one to protect other work.

```sh
target/release/ebo --memory-limit 512M run examples/queries/shortlist.ebo
```

[Read what the limit counts](cli.html#limit-memory). For training, [recompute activations](accelerator.html#trade-computation-for-activation-memory) instead of keeping them.
