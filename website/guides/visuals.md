# Ebo in twelve diagrams

Each picture is a small experiment. Change one thing and watch what survives. **Edit in Ebo** opens the exact program for your setting, including the data files it uses. The site runs all 158 settings through Ebo when it builds.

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
