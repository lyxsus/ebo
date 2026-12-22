# Ebo in pictures

Each picture is a small experiment. Change one thing and watch what survives. Open the current program or replay in the playground to see the exact inputs. The site checks all <!--state-count--> settings with Ebo when it builds.

## Read a graph

- [One record, six facts](#one-record-six-facts) · Turn a sentence into edges.
- [A book worth reading](#a-book-worth-reading) · Trace two paths to one answer.
- [One paper or several?](#one-paper-or-several) · Move a join and change the question.
- [Two reasons, one answer](#two-reasons-one-answer) · Delete evidence without losing the row.

## Change the rules

- [Follow an inference](#follow-an-inference) · Reverse an edge and decide which rules are available.
- [A rule for the directory](#a-rule-for-the-directory) · Compare editing the data with editing the policy.
- [Exactly enough seats](#exactly-enough-seats) · Turn a seating problem into a line on a grid.
- [A shortlist in motion](#a-shortlist-in-motion) · Follow a ranking through six revisions.

## Look inside a computation

- [Which columns line up?](#which-columns-line-up) · Catch a plausible but wrong dot product.
- [Merge two attention pools](#merge-two-attention-pools) · Find the number a distributed message needs.
- [How much must we keep?](#how-much-must-we-keep) · Discover the cost of supporting deletions.
- [A program with a proof](#a-program-with-a-proof) · Separate a false result from an invalid computation.

## From a byte to a working controller

- [Four numbers in a byte](#four-numbers-in-a-byte) · Pack values into a single byte.
- [Inside a controller](#inside-a-controller) · Scrub through a 24-event replay.
- [A switch with evidence](#a-switch-with-evidence) · Distinguish a lookup from its proof.
- [Three passes or one](#three-passes-or-one) · Trace the wiring of an indexed selection.
- [Is a shortcut worth storing?](#is-a-shortcut-worth-storing) · Change a memory budget and forecast how much work a shortcut saves.

## From a prompt to a prediction

- [Can the future change the past?](#can-the-future-change-the-past) · Change one input to a masked attention layer.
- [Feed a prediction back](#feed-a-prediction-back) · Follow six steps of a tiny decoder.
- [Same seed, different choices](#same-seed-different-choices) · Compare two ways of filtering the candidates for the next token.

## One record, six facts

A comma adds another value. A semicolon changes the property. Each class after the colon contributes a type fact. Switch off both employers and compare the remaining branches.

<!--visual:record-->

The crossed-out words are a visual editing aid. Open the program to see the valid [data syntax](data.html) after each change.

## A book worth reading

Ada is looking for books about maps or music. The atlas covers both. Try turning off just **music**. Which book disappears? What happens to the other book’s explanation?

<!--visual:books-->

The question asks for books. If we returned book and topic together, each path would get its own row. A particular way to fill in all the names in the question is called a **witness**.

## One paper or several?

Four reviewers opted in. They need experience with graphs and logic. The middle columns show which paper covers each topic. For Bo, focus on b1, which covers both.

<!--visual:join-->

When both topic tests share a paper identifier they must agree on its value. Hide that identifier before combining the tests and each can use a different paper. [Compare the two patterns](playground.html#queries/witnesses.ebo).

## Two reasons, one answer

The request accepts a paper on either topic. Bo wrote b1 on both. A second condition requires a Researcher, and Bo qualifies through a subclass rule. Remove a topic, restore it, then disable the rule.

<!--visual:proof-->

The counters cover the entire [review dataset](playground.html#review). The drawing follows just Bo and b1. The two topic paths are alternatives. The class proof is required for either one.

## Follow an inference

The directory says the lab employs Bo. The query looks in the opposite direction, from Bo to the employer. Only one of these profiles knows how to use the declared inverse property.

<!--visual:infer-->

Turn off **Inverse fact**. Now the source already says Bo works there. The RDFS profile can infer Fellow from the domain of employer, then Researcher from the subclass. [Inspect the inference rules](reasoning.html).

## A rule for the directory

An address book requires at least one job per contact. One client accepts two jobs, another can import just one. What would each need to change?

<!--visual:shape-->

Deleting a second employer might make a true statement disappear. Raising the limit preserves the data but changes what the receiving application must support. [Query the SHACL report](playground.html#reasoning/reports.ebo).

## Exactly enough seats

Each dot represents a whole number of four-seat tables across and six-seat tables up. The line shows combinations with exactly the requested capacity. Only dots on that line are solutions.

<!--visual:solve-->

Move from 24 to 25 to 26. At 25 there’s a line and no solutions. We can say that confidently because the solver checks the full finite range. [Try an incomplete search](playground.html#math/search.ebo) for contrast.

## A shortlist in motion

Reviewers need two relevant papers and no conflicts. Only eligible people reach the model. The score is the count of graphs matches minus the count of logic matches.

<!--visual:rank-->

At revision 1 Bo loses a logic match, so the score rises. At revision 2 the entire paper stops matching. At revision 4 the paper is back but a conflict prevents ranking. [Follow the full policy](live.html).

## Which columns line up?

The model weights are 2 for art and 7 for math. The input has 5 art features and 1 math feature. Both vectors have length two. That’s not enough information to line them up.

<!--visual:axes-->

Choose **By name** and reverse the features again. The correct score stays at 17. [See how Ebo represents axes](planning.html).

## Merge two attention pools

Two machines summarize disjoint sets of tokens for the same query. They always report the same local answers, 2 and 8. The circle sizes indicate how much weight each answer represents.

<!--visual:pool-->

If the left mass is 3 and the right is 1, the correct mean is `(3 × 2 + 1 × 8) / 4 = 3.5`. The ordinary average gives 5. The [pooling program](playground.html#neural/merge.ebo) checks an exact merge for positive weights. Training can [require more information](playground.html#neural/backward.ebo).

## How much must we keep?

Can a person have at most one employer? The four digits mark which of four possible employers appear. Each peach number labels a group of inputs that the program can treat alike. The numbering is illustrative.

<!--visual:memory-->

With insertion, adding West to a set already containing West is harmless. Adding it to a set containing only East changes the answer. With deletion, even two failing sets can behave differently. [Find an edit that separates them](playground.html#compiler/observations.ebo).

## A program with a proof

The compiler reads `x` twice, adds the two values, multiplies by three and checks equality with 42. This drawing follows the calculation. The playground exposes the instructions and their proof.

<!--visual:code-->

Move away from 7. A checked program can perfectly well return `false`. The [verifier](verified-compiler.html) checks how the code was produced. It doesn’t promise you’ll like the result.

## Four numbers in a byte

A tiny image has four pixels and four shades of gray. Two bits suffice per pixel. The top row shows the values in reading order. Follow the lines to see where the bits land when you write the byte as a number.

<!--visual:byte-->

The first value goes into the least significant bits. With the original values, reading the byte from high to low gives `11 10 01 00`. That is `e4` in hexadecimal. [Compare three ways to write this tensor](binary.html).

## Inside a controller

A controller reads one event at a time. Two state numbers determine how to handle the next event. A row of sixteen bits travels through four selections per step. Move to step two and look at which numbers from step one reappear.

<!--visual:trace-->

Each position on the slider replays the events from the start. **Edit replay** opens exactly that prefix. Ebo compares the original program with the checked plan on every step. Try the [whole replay](playground.html#skill) or [look inside the package](skills.html).

## A switch with evidence

Press toggles the switch. Hold leaves it alone. The two rows and two columns cover all possible inputs. Why is one cell backed by two records if its stored answer needs just one bit?

<!--visual:toggle-->

Two witnesses can support one result. The original relation is what lets `why` find them again. See [how the table is checked](packing.html) and try giving the two sources different answers.

## Three passes or one

A gather takes a list of positions and reads them in order. Pass two uses the same position twice. Follow the colored lines to see why a route can copy one input and lose another.

<!--visual:route-->

The drawing traces the complete route back to the original input. For three passes, the intermediate arrays disappear. Ebo also [runs all three passes separately](playground.html#binary/routes.ebo) so you can compare the answers.

## Is a shortcut worth storing?

The controller has 64 possible input cases. Sequential dispatch applies four operations per visit. Direct dispatch stores a shortcut for each case. A dictionary can share repeated shortcuts. Which one wins if every case is visited once?

<!--visual:budget-->

The dashed bars exceed the selected budget. The measurements here count indexed reads, including construction, under a uniform forecast. They predict work in [this cost model](packing.html). They do not measure seconds or change the actual sequence of 24 events.

## Can the future change the past?

A decoder predicts from the prefix it has read. We’ll give it all four inputs at once. Each row mixes the values at the top using the fractions in that row. Can we still stop the first three predictions from seeing the fourth input?

<!--visual:mask-->

Move the last value from 8 to 0. With the mask, the first three averages stay at 2, 3 and 4. Switch to **No mask** and all four rows average all four inputs. The fractions are equal here because the [attention scores](transformers.html#keep-the-future-out) start tied.

## Feed a prediction back

The first two IDs in lilac are the prompt. Each bar shows the raw score for one possible next ID. The decoder picks the largest one, shown in peach. What happens to that ID on the next step?

<!--visual:predict-->

Run the sixth step with prompt [0, 1]. The result is the same eight IDs as in the [complete decoder](playground.html#transformers/greedy.ebo). Change the second input. The repeating pattern comes from the model’s hand-picked weights. The program calls the model again on every longer list.

## Same seed, different choices

Four equal scores make it easy to see the order of operations. The first row marks the IDs that survive the top-k filter. The second shows each remaining chance after the cumulative probability cutoff, top-p. The seed makes the draw repeatable.

<!--visual:draw-->

Leave the seed at zero. The draw starts at ID 3. Change **Top 4** to **Top 2** and the same seed picks ID 1. Set **p = 0.5** and just ID 0 remains. Greedy decoding always takes the first tied ID. [Try changing the temperature](transformers.html#choose-the-next-id) to see how sampling and greedy decoding meet.
