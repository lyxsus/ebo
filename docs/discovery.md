# What the Ebo compiler can discover

[First evaluator contract](foundations.md) · [Joint search for codes and composition](composition.md) · [Reproduce the checks](../conformance/README.md)

For executable Rust examples and their limits see [Checked discovery](checked-discovery.md).

**Design study.** Start with the consumer's observation and ask which inputs
can affect it. A successful search returns a proposed implementation, a
checkable reason it is sufficient and the conditions under which that reason
holds. A failure can return a distinguishing input, an unmet requirement or a
search limit. These are different outcomes.

The examples below use several established techniques. The derivations specify
the exact fragment tested here. They make no priority claim and introduce no
required Ebo runtime dependency.

## 1. Infer a connection, then check it

Represent the four paper positions in the reviewer question by four slots.

```text
author(a, r)    topic(g, graphs)    author(b, r)    topic(l, logic)
```

There are 15 partitions of `a,g,b,l`. `0000` requires one paper for both
topics. `0011` allows one paper per topic. `0110` exchanges the identical
author occurrences. Distinct slot names permit the same value.

Of the 15 candidates, 12 return all four reviewers on the example. Two
additional cases suffice to isolate the intended membership behavior. No
single case among the 512 three-paper graphs does. In the first case Bo
wrote a paper about graphs. A paper with no recorded author covers logic. In
the second case Bo's paper covers logic and a paper with no author covers both.
The test oracle says no in both cases. A search that keeps only the first
fitting wiring cannot use this information.

Check the result using the [conjunctive query containment criterion](https://courses.cs.washington.edu/courses/cse599d/25sp/lectures/lecture05.pdf#page=24).
For `L ⊆ R` under set projection, supply a map from **R into L** preserving
the interface and constants and sending each R atom to an L atom. Compose
the map with any satisfying L assignment to get a satisfying R assignment.
A map in each direction certifies equal key sets. When no map exists on
unconstrained ground graphs, freeze L's variables to fresh distinct IRIs.
Its canonical graph supplies a counterexample. A constrained theory may
exclude that graph, so check admissibility before using the counterexample.

[The wiring probe](../conformance/finite/wiring.ebo) covered 225 ordered
comparisons. It found 107 maps and 118 separating canonical graphs. The
512 finite graphs distinguish six membership behaviors and eleven witness
count behaviors. For example, `0000` and `0010` always give the same key set,
yet yield one and two witnesses for Bo. Maps alone cannot license a rewrite
that has to preserve counts, source occurrences, effects or future proof
requests. Recheck the requested observer.

### A connection can also expose a cheaper plan

In [review.ebo](../examples/review.ebo), fix the work `w`. Removing its slot
disconnects the reviewer from the topic. This gives two sets per work.

```text
R(w) = authors(w) ∩ optedIn(q) ∩ members(Researcher)
T(w) = topics(w)  ∩ topics(q)
```

The complete witnesses for that work are exactly the product `R(w) × T(w)`.
Each reviewer yields one answer key if `T(w)` is nonempty. Share that topic
set between keys. The [recognizer](../conformance/finite/factors.ebo)
looks only at the variable occurrences. It accepts the pattern under all
120 atom permutations. Adding `interestedIn(r,t)` reconnects the leaves.
The recognizer declines and leaves the general join available.

This is a small use of [factorized query results](https://arxiv.org/abs/1104.0867)
and [variable elimination](https://arxiv.org/abs/1504.04044). The same mapping
can determine which axes must remain shared in sparse contractions. Choose
the element algebra explicitly. Boolean existence, natural-number path counts
and distinct work counts require different treatment. A shared variable must
remain available until all dependent factors have been combined.

## 2. Derive the information a consumer needs

Let `K` be a nonempty set of admissible situations. For a deterministic exact
observer `O` and public transitions `e`, define

```text
a ≡ b    iff    O(u(a)) = O(u(b)) for every allowed finite edit word u.
```

Include the empty word. Assume total transitions on a fixed domain, or make
failure an explicit observable outcome. This equivalence is stable under each
edit, since an edit followed by a word is itself a word. Any sufficient
deterministic summary with updates must distinguish unequal classes. The
classes themselves suffice. Changing the allowed actions changes the answer.

**A row can be certain while its witness is unknown.** Suppose all shared
premises hold and exactly one of b1's topics is present. The row is guaranteed.
Either particular topic may be absent. If instead the two topics are both
present or both absent, the individual possibilities for each topic are
unchanged, while membership is unresolved. Keep the joint constraint.

```text
every allowed graph has some witness       ∀ graph ∃ topic
one witness works for every allowed graph  ∃ topic ∀ graph
```

These are distinct observations. See also [How to Define Certain Answers](https://ijcai.org/proceedings/2015/609).
Under a finite Boolean interpretation with indicator polynomials, restriction
to a known fact is substitution, conjunction is multiplication and disjunction
is `a + b − ab`. For nonzero `K`, an indicator `f` is certain when `Kf = K`,
impossible when `Kf = 0` and open otherwise. If `K = 0`, report inconsistent
premises. This use of zero requires a complete finite model of the choices.
It does not turn a missing RDF triple into a universal negative assertion.

### Decide which fact to acquire

For each legal read, substitute both outcomes and simplify the residual
observations. If the current knowledge decides the request, stop. Otherwise
choose a read that minimizes its cost plus the conditional expected cost of
the two residual decisions. Decline if an unresolved reachable branch has
no legal continuation. The search can be exponential even with memoization.

[The decision probe](../conformance/finite/knowledge.ebo) gets its expression
from the review facts. There are four shared premises and two pairs of topic
premises. With eight independent, fair, initially unknown bits and unit read
cost, every bit affects some possible answer. An optimal adaptive decision
uses `261/128` reads on average and eight in the worst case. It first tests
the four shared requirements, stopping at any failure. If all pass, it tries
the two topic pairs, stopping at the first successful pair. The expected cost
is `1 + 1/2 + 1/4 + 1/8 + (1/16)(1 + 1/2)(1 + 3/4)`. All 256 executions agree
with the direct predicate. This models a conditional information cost,
excluding planning cost, indexes, caching, I/O and real workload frequencies.

With the exclusive-topic premise, existence costs zero further reads and
identifying the witness costs one. If neither read is available the planner
can still establish the row. Authority to read does not by itself authorize
disclosing an inferred secret. Output policy needs a separate check.

### Where a unique weakest summary breaks

For allowed answer sets `A(x)`, a decoder receiving message `m` can choose
a valid answer exactly when the intersection of `A(x)` over every source
with message `m` is nonempty. Pairwise compatibility is insufficient.

```text
first   {a, b}     second   {b, c}     third   {a, c}
```

Every pair can merge. All three cannot. There are several incomparable
two-message solutions. For a snapshot with arbitrary encoding and no edits,
the minimum number of messages equals the size of a smallest set of answers
meeting every allowed set. A decoder's range must hit every set, and any
hitting set gives a decoder by selecting a permitted member for each input.

[Exhaustive checks](../conformance/finite/contracts.ebo) on 343 nonempty
three-world, three-answer tables found 96 without a single coarsest valid
partition, including six with pairwise but no joint compatibility. Approximate
numerical agreement can also be nontransitive. Keep alternative plans and
their budgets. An optimizer cannot freely merge approximate equalities.

## 3. Synthesize an exact linear message and its updates

Suppose the consumer asks for expected observations of any normalized
mixture `w` over a finite world set. Stack the observables as rows of `O`.
Each allowed edit moves the mixture by a deterministic matrix `T_e` whose
column i is the unit vector at the new world for i. Expectation is linear in
`w` even if an observation is nonlinear in an individual world.

1. Start with the constant row of ones and the independent rows of `O`.
2. Visit retained rows in breadth-first order. For each row `r` and edit
   `e`, keep `r T_e` if it adds an independent direction. Record the edit
   word and original observation producing each row.
3. Stop when no new row appears. With n worlds there are at most n independent
   rows. Call the final basis matrix `B`, including the constant.
4. Solve and check `O = D B` and `B T_e = U_e B`. Decode with `D` and update
   with `U_e`. The first coordinate of `B w` is known to equal one.

**Sufficiency.** Verifying the identities on point masses checks them for
all mixtures. Induction over an edit word gives all future expected outputs.
The equal columns of `B` also identify the exact deterministic state classes.
A first differing row yields a distinguishing edit. Breadth-first expansion
gives a shortest word since the rows through depth k span all observations
through that depth. Prepending each edit preserves linear combinations.

**Minimality.** Each retained nonconstant row is itself a requested future
observation. Check its origin by replay. An invertible square minor of `B`
certifies independence. If another linear message `E w` omits a required
direction from the span of `[ones; E]`, there is a vector `v` with zero sum,
`E v = 0` and a nonzero change in that direction. Move a strictly positive
mixture by sufficiently small amounts in opposite directions along `v`.
The same message would need to decode two different answers. The minimum
is therefore `rank(B) − 1` real linear measurements, even with a nonlinear
decoder.

The method is related to [weighted automaton minimization](https://arxiv.org/abs/2009.01217)
and [predictive state representations](https://arxiv.org/abs/1207.4167).
It assumes exact arithmetic, every normalized mixture, a fixed observation
family and publicly specified edits. It says nothing by itself about bits,
privacy, throughput, finite precision or a different family of worlds.

[The finite implementation](../conformance/affine.py) uses rational row
reduction. Its [checks](../conformance/check_observations.py) recover the
following results from the count condition in [observations.ebo](../examples/compiler/observations.ebo).
The host supplies the allowed edits. Each cell gives deterministic states
and nonconstant real coordinates, in that order.

| View rebuilt after each edit | No edits | Add a key | Add or remove |
| --- | ---: | ---: | ---: |
| Asserted employers | 2 / 1 | 6 / 5 | 16 / 15 |
| Either alias entails both | 2 / 1 | 4 / 3 | 16 / 15 |
| Both aliases count as one | 2 / 1 | 5 / 4 | 16 / 15 |

These are three explicit view functions. The [validator probes](../conformance/check_views.py)
check related RDF examples separately. A shortest distinction or a verified
absence of one agrees with a last-write oracle on all 2,304 ordered pairs
across the nine conditions.

### Reusing a sampled function

Let one Boolean function be sampled once and used twice.
`p = Pr(f(0)=1)` and `q = Pr(f(1)=1)` determine its one-call marginals.
For the second call the basis search retains one extra measurement,
`r = Pr(f(f(0))=1)`. Over the four possible functions this equals
`Pr(f(0)=1 and f(1)=1)`. The remaining output decodes as `p + q − r`.
No multiplication of independent probabilities is justified. The shared
function identity plays the same role as a shared paper variable.

The extra row was selected from the requested observations. The algorithm
was not given its product interpretation. Exact reconstruction holds on the
four point masses and on all 165 mixtures with weights in eighths. For
functions on two, three and four values, the dimensions increase from
2 to 3, 6 to 12 and 12 to 24, respectively, when sequential reuse is requested.

Expected outputs at each future time also need not preserve their joint
distribution. For hidden bits with a swap operation, the equal mixtures of
`00,11` and of `01,10` have identical marginal expectations at every time.
Equality of the two bits distinguishes them. Adding this joint observation
raises the required dimension from two to three.

## 4. Avoid enumerating worlds for editable Boolean facts

Assign one Boolean variable `x_i` to each optional assertion occurrence in
a fixed dictionary. A fact with several sources is supported by their
disjunction. Conjoin the required facts for a full assignment. Disjoin its
alternatives for a projected key. Preserve the original source and proof
structure separately, since Boolean simplification can erase it.

Every real function on this cube has a unique multilinear polynomial in
the monomials `x_A = ∏_{i in A} x_i`. At a world S the monomial is one
exactly when A is a subset of S. Evaluating in order of increasing set size
gives a triangular system with unit diagonal. This proves independence and
uniqueness. See [Boolean polynomial representations](https://assets.cambridge.org/97811070/38325/excerpt/9781107038325_excerpt.pdf)
and [database provenance circuits](https://arxiv.org/abs/2407.01127).

The following rules derive the exact span in section 3 from symbolic
support. Assume arbitrary mixtures over the whole cube, exact expected
scalar outputs and the ability to set **each** bit individually as specified.
Remove zero coefficients after combining terms. Always omit the constant
from the transmitted coordinates.

- **Removals only.** Retain precisely the nonconstant monomials occurring
  in the requested polynomials. Setting a bit to zero kills terms containing
  it. Conversely, the operator `I − setZero(i)` selects precisely those terms.
  Applying one of these two operators for every variable isolates any desired
  term. It is therefore in the span of future observations.
- **Additions only.** Express each polynomial in absence variables `y_i = 1 − x_i`.
  Insertion sets the corresponding y to zero. Apply the preceding result.
- **Both operations.** Start from the monomials isolated by removals.
  Inserting a bit drops its factor from a product, exposing any subset of its
  variables. The required family is exactly the union of the power sets of
  all nonzero masks. It is closed under both operations and each member is
  necessary. A future operation on several constrained bits may invalidate
  this argument.

The coordinate for A is the joint moment `E[x_A]`. No independence assumption
is needed. After removing i, each moment containing i becomes zero. After
inserting i, each becomes the old moment for `A minus {i}`. Other moments
stay unchanged. An arbitrary source distribution still has to supply these
moments or a representation capable of answering them. Counting dimensions
does not make computing the moments cheap.

### A worked boundary on the actual review graph

For Bo and b1 let `C` denote the four common facts, `G` the two topic edges
for graphs and `L` the two for logic. Each letter stands for a product of
its fact indicators. The two witnesses are `CG` and `CL`. The key indicator
is `CG + CL − CGL` by inclusion and exclusion. Knowing only the two witness
probabilities can lose the probability that both hold.

[Symbolic checks](../conformance/finite/lineage.ebo) give these minimum
linear dimensions for expected observations of arbitrary mixtures.

| Requested marginals | Remove only | Add only | Either |
| --- | ---: | ---: | ---: |
| Two Bo/b1 witnesses | 2 | 111 | 111 |
| The Bo/b1 key | 3 | 159 | 255 |
| All nine witnesses individually | 9 | 326 | 326 |
| All seven keys individually | 11 | 408 | 541 |

The 33 source occurrences admit `2^33` subsets. Only 27 occur in the key
formulas. Requesting the single probability that **all seven rows hold
together**, after arbitrary individual insertions and removals, introduces
a nonzero product of all 27 relevant variables. The minimum becomes
`2^27 − 1 = 134,217,727`. One new joint observation can destroy the savings.
The program counts this family without allocating it.

This is a bound on one reusable linear summary of an arbitrary distribution.
A concrete graph, a factored distribution, a fixed edit policy or an
interactive sender can have vastly cheaper representations. The ordinary
M1 evaluator uses no world table or moment vector.

[The symbolic oracle](../conformance/finite/lineage.ebo) enumerates possible *witnesses*
on the union graph and propagates every type-support alternative. It avoids
enumerating the worlds for the large count. Polynomials, witnesses and even
the compressed family counter can still grow exponentially. Keep factored
circuits, exploit small separators and use explicit work limits. On overflow
retain the original expression or report an unsupported plan. The checker
compares all Boolean predicates on three facts against independent rank
calculations and checks 6,018 review snapshots against graph recomputation.

## 5. Synthesize a neural message

Can the compiler find the extra scalar for a pooled attention answer without
being told to transmit a normalizer? [The search](../conformance/finite/attention.ebo)
starts from a chosen family of representations. A pool is a multiset of tokens.
A feature is a sum over tokens. A decoder is a ratio of two unknown linear
combinations of these features. This choice makes a merge possible by adding
the two coordinates. It is substantial human guidance.

[Joint search](composition.md) removes the assumption that the coordinates
add. It also tests ordered processes and a nonlinear decoder for variance.

Use t for a logit in base-two units, v for a scalar value and optionally
`w = 2^t` as a primitive. Integer t makes the training data rational. Search
monomials up to degree two in these primitives, including the constant.
For each pool X with oracle output m, form a homogeneous linear equation

```text
p · features(X) − m (q · features(X)) = 0
```

The data are the 21 singletons and 210 distinct unordered pairs from seven
integer logits and three token values. The smaller linear systems have no
nonzero solution. With the exponential primitive and degree-two products the
20 unknowns have rank 19. The single direction, up to scale, gives

```text
P(X) = sum(w v)
Q(X) = sum(w)
m(X) = P(X) / Q(X)
```

**Why this covers arbitrary pool sizes.** The checker knows the mathematical
target and verifies a strictly positive denominator for each token. Write
p and q for the two proposed one-token contributions. For two arbitrary
tokens i and j it checks the polynomial identity

```text
p(i) w(j) + p(j) w(i) = q(i) w(j) v(j) + q(j) w(i) v(i)
```

It compares coefficients with independent positive weights. Taking i equal
to j supplies the diagonal. Summing over all pairs gives the cross-multiplied
identity for any finite nonempty multiset. This is a proof relative to the
specified real operation. A black-box fit alone could agree on every pair
and behave differently on triples. The executable additionally checks 2,475
splits of four-token multisets from a disjoint alphabet, including empty shards.

**Why an extra quantity is necessary.** Two pools with the same mean m and
different positive masses s and t look identical locally. Merge each with
a token of unit weight and value v different from m. Their answers differ by
`(s − t)(m − v) / ((s + 1)(t + 1))`. Every exact summary supporting arbitrary
partners must distinguish the masses. One scalar alongside the local mean
suffices. This establishes necessity of additional information when sending
the mean, without making a claim about arbitrary nonlinear bit encodings.

This is a concrete instance of [algebraic aggregation](https://datavis.cs.columbia.edu/files/papers/olap.pdf#page=7).
Related synthesis work includes [join discovery for divide and conquer](https://www.cs.toronto.edu/~azadeh/resources/papers/pldi17-ex.pdf)
and [batch to streaming transformations](https://arxiv.org/abs/2404.04743).
For execution, compare the [online normalizer](https://arxiv.org/abs/1805.02867)
and [FlashAttention](https://arxiv.org/abs/2205.14135).

### Four ways a mathematically valid message fails

1. **Numerics.** Three equal natural logits `2^24`, values `0,0,1`. Split the
   first two from the last. In binary32 the two log masses round to the
   same number, erasing the difference between weights two and one. Combining
   the means returns `1/2` instead of `1/3`. Subtracting a maximum *after*
   transmission cannot recover the lost bit. Use a shared offset before
   rounding, a separate scale and shifted sum, or sufficient precision
   under a tested range and tolerance. Include an empty-pool policy.
2. **Backward observation.** With equal logits, values `[0,2]` and `[1,1]`
   have identical forward summaries. Their gradients with respect to the
   logits differ. Keep keyed inputs or a valid recomputation route on the
   sender if gradients are required.
3. **Changed consumer.** A different query, head, mask, stochastic draw or
   model revision can change the weights. Overlapping shards can double
   count a token. Revalidate identity and disjointness before merging.
4. **A different aggregation.** In [top two](../examples/neural/top-two.ebo)
   fixed scores with permuted local values keep every score-only summary
   unchanged but change the global result. Preserve the value pairing or
   permit another message.

## 6. Put discovery outside the trusted evaluator

Use resolved slots, the requested observation and explicit assumptions as
the common interface. The proof object varies with the claim.

| Proposal | Check | If checking fails |
| --- | --- | --- |
| One RDF answer | Replay each raw support and the entire binding | Reject the witness |
| Complete class extension | Check descending paths and closure | Recompute from assertions |
| Equivalent positive key sets | Check head-preserving maps both ways | Keep the original or show a separating graph |
| Sufficient linear summary | Replay decoder and update identities | Supply a missing direction or keep the original |
| Minimum dimension | Also replay row origins and an invertible minor | Drop the minimality claim |
| Approximate kernel | Enforce the declared error contract and valid domain | Choose a supported fallback |
| External action | Check authority and current state at execution | Return a denied or stale action |

This architecture draws on [oracle-guided component synthesis](https://people.eecs.berkeley.edu/~sseshia/pubs/b2hd-jha-icse10.html)
and [proof-carrying code](https://www.cs.cmu.edu/~rwh/students/necula.pdf#page=25).
An ordinary RDF description can record a proposed law and its scope. Selecting
a search strategy, verifying a law and granting execution authority stay
independent. A compiler can learn better proposals without letting a proposal
change its own acceptance rules.
