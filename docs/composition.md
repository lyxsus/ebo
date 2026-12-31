# Discovering a code and its merge operation together

[Foundations](foundations.md) · [Observation and discovery](discovery.md) · [Executable checks](../conformance/README.md)

The first evaluator only needs scoped variables, a fixed graph view and a
precise observation. This study asks what becomes possible once that
interface is available to a compiler. All results below are exact finite
checks or explicitly scoped mathematical arguments. No model was trained,
no device was timed and no synthesis engine ships in the frontend.

## Which operation is already determined?

Suppose the source composes two pieces as `x · y`. We want a code E, merge M
and decoder D satisfying

```text
D(E(x))          = F(x)
M(E(x), E(y))    = E(x · y)
```

For exact behavior, identify two pieces when **every legal context** gives
the same observations. Include the empty context. Require contexts to be
closed under composition, to track types and to admit replacement on either
side of a merge. If legality itself is observable, include it in the result.

Now `x ≡ x'` and `y ≡ y'` imply `x · y ≡ x' · y'` by replacing one side at
a time inside an arbitrary surrounding context. Thus `[x] ⋆ [y] = [x · y]`
is well defined. Every sufficient deterministic code must distinguish any
two classes separable by a context. These classes themselves form a
minimal code. This is the idea behind [syntactic monoids](https://arxiv.org/abs/1804.03011).

The statement assumes the full legal contexts are known. A partition learned
from probes can still split later. A partial operation with preconditions
hidden from the observer may require a separate argument. Approximation
or several acceptable outputs may give no coarsest partition at all.

### Three increasingly demanding interfaces

Consider a stream of characters and the question “does this end in ab?”

- Reporting the present answer needs two states.
- Continuing the stream on the right needs three. Remember whether the
  prefix ends in a, ends in ab or neither.
- Merging independently encoded chunks needs five. Represent a chunk by
  what it does to *each possible incoming state*. The empty word, a, b, ab
  and bb represent the five transformations. The empty word and b behave
  identically from the initial state under every suffix. Prefixing a separates them.

For an RDF set of at most six possible keys, consider the condition
`count(keys) <= 2`. With **externally guaranteed disjoint chunks**, counts
saturated at three suffice. All four counts are necessary. To distinguish
any two counts among zero through three, take nested example sets and append
a disjoint set that pushes only the larger one over two. A code that must
also decide disjointness needs more information.

Arbitrary union needs 23 states. Remember the empty set, each of six
singletons, each of fifteen pairs and one overflow state. Distinct small
sets are separated by adding a pair that contains one but omits an element
of the other. Arbitrary addition and removal need all 64 states. One can
reset all but a distinguishing bit to leave two other bits high. On the
4,096 ordered pairs, blindly adding counts gives 75 incorrect answers,
all on overlapping inputs. [Reproduce both examples](../conformance/finite/composition.ebo).

## Learn from continuations

For a nonempty attention pool X, write m for its weighted mean and Z for
its unknown total weight. Append one unit-weight token with value y other
than m, producing result r. Then

```text
r = (Z m + y) / (Z + 1)
Z = (y − r) / (r − m)
```

The current mean and one adaptive probe distinguish exactly the same pools
as the mean and mass under arbitrary disjoint future pooling. Different
means are visible now. Equal means with different masses separate under the
probe. Conversely equal means and masses give the same weighted sum and
remain indistinguishable after every allowed merge. For vectors, choose a
differing component. For constant-valued domains no such probe exists and
the mass may be irrelevant.

Take tokens `(t,v)` with integer logits t from zero through three, weights
`2^t` and values −1, 0 or 1. The 454 nonempty multisets of size at most three
have 101 classes by m, 213 by m and any single fixed token probe, and 231
by m and all twelve probes. A unit probe of value −1, changed to zero only
when m equals −1, recovers all 231 classes. These are finite counts. The
identity above supplies the general argument for positive weights.

### Discover additive coordinates without an exponential in the search

Give the search only anonymous letter counts and the observed partition.
Assume an additive coordinate on letters. Every equivalent pair of multisets
imposes an equation. Their count-vector difference must have zero inner
product with the vector of unknown letter contributions.

[The check](../conformance/finite/composition.ebo) obtains ten independent
constraints on twelve letter values. Normalize a basis of the two-dimensional
null space. Up to coordinates its entries are `A = sum(w(1−v))` and
`B = sum(wv)`. Enumerate arithmetic trees over A,B with zero, one and two
binary operations. Among 2, 16 and 256 expressions respectively, only
`B/(A+B)` and the denominator permutation fit.

Repeating with hidden weight tables `[1,1,1,1]`, `[1,2,4,8]` and `[1,2,5,10]`
recovers the corresponding tables. Each decoder passes all 5,733 multisets
of lengths four and five on its alphabet. The finite table alone does not
identify the weight function outside that alphabet. The exponential is our
interpretation of one table.

### Separate available information from search budget

[Another search](../conformance/finite/probes.ebo) receives a current answer m,
answers p,q after appending one of two probes, constants zero and one, and
the operations `+ − × /`. Each proposed scalar may use at most three binary
operations. Candidate merges include arithmetic, minimum, maximum, either
projection and Boolean XOR. A decoder gets one arithmetic operation.

On six singleton tokens and 36 ordered pairs, probes `(0,0)` and `(0,1)` give
5, 32, 230 and 2,157 new behavior vectors at costs zero through three. Among
solutions are `p/(q−p)` and `1/(q−p)−1`, each merged by addition, followed
by division. They represent the weighted sum and mass. Separate controls
recover maximum, product, right projection and XOR.

Of fifteen distinct probe pairs, twelve have differing values and hence
sufficient information. At least one value differs from m, and the previous
identity generalizes by multiplying its right side by the probe's known
weight. The three equal-value pairs fail whenever the pool mean equals that
value and different masses are possible. The bounded grammar succeeds on
only four pairs and none of six repeated probes. Adding the constant two
repairs both same-logit pairs of values −1 and 1. Failing to synthesize a
decoder only establishes a limit of this search.

## Fit the merge and decoder jointly

[The joint search](../conformance/finite/merge.ebo) drops the assumption that
each scalar merges independently. For a nonempty chunk X obtain the answer
m and two answers p,q from **prepending** the tokens `(0,0)` and `(0,1)`.
Direction matters for ordered computations. Enumerate arithmetic expressions
over these three observations, zero and one through two binary operations.
Choose one or two coordinates and append a leading constant one.

For each proposed output coordinate i, fit a matrix `C_i` such that the
merged coordinate equals `uᵀ C_i v` for the two encoded chunks u,v. This
allows products across different coordinates and constant offsets. For a
candidate to work, every row and column in each pair table must be in the
span of the singleton coordinate columns including the constant. Prune on
this necessary condition. Require independent singleton anchors. On the
square anchor matrix V with pair outputs H, solve `C_i = V⁻¹ H V⁻ᵀ`.
Search for a decoder in the two-operation arithmetic grammar.

[The tests](../conformance/finite/merge.ebo) use nine letters with
t from zero through two and v from −1 through 1, plus all 81 ordered pairs.

| Task | Sample-distinct features | Pass individual rank bound | Jointly closed on pairs | Also decodable |
| --- | ---: | ---: | ---: | ---: |
| Attention | 267 | 19 | 26 | 3 |
| Ordered recurrence | 108 | 62 | 937 | 472 |

These counts depend on the grammar, sample, exact arithmetic and anchor
rule. They count candidate states, which can differ only by a coordinate
change. They do not count independent algorithms. We select a readable
representative for each task after the search.

### Attention

Let N be the weighted sum and Z the total weight. On prepending the probes
`p = N/(Z+1)` and `q = (N+1)/(Z+1)`. Thus

```text
encode(X)           = (p/(q−p), 1/(q−p)) = (N, Z+1)
merge((a,b),(c,d))  = (a+c, b+d−1)
decode(a,b)         = a/(b−1)
```

The fitted merge is symmetric. Positive weights guarantee a valid denominator
for nonempty pools. A production sender can compute the statistics directly
once the identity is established. Computing tiny differences between two
rounded probes could be unstable.

### Ordered recurrence

Process each token by `x ↦ 2^t x + v` starting from zero. Each chunk acts
as an affine function of the incoming state. Prepending the second probe
starts the recurrence at one. The first coordinate is the offset and the
second is the slope.

```text
encode(X)           = (m, q−m)
merge((a,b),(c,d))  = (c+d a, d b)
decode(a,b)         = a
```

The order follows from applying the first affine map and then the second.
This operation is associative and generally noncommutative. Both fitted laws
pass exact checks on the homogeneous basis triples. This certifies
associativity because both bracketings are trilinear. Each selected
representation also passes 16,000 state and output checks on all three-token
words from twenty letters with both groupings. The identities above explain
the generalization. Associativity by itself cannot prove the chosen decoder
implements the intended operation.

## Changing the decoder changes the dimension

Consider population variance of a nonempty sequence X of length n.
For i zeros followed by j ones the output is `ij/(i+j)²`. For arbitrarily
many different positive i and j this gives a matrix of unbounded rank.
Indeed, square submatrices indexed by 1 through k are Gram matrices in
the space of square-integrable real functions on the positive half-line.

```text
g_i(t) = i sqrt(t) exp(−i t)
integral from 0 to infinity of g_i(t) g_j(t) dt = ij/(i+j)²
```

These functions are independent. Divide by `sqrt(t)` and substitute
`z = exp(−t)`. A vanishing combination would be a polynomial vanishing on
the entire interval (0,1). Hence each square Gram matrix has full rank.
A d-dimensional bilinear merge followed by a linear decoder would factor
the same matrix through d coordinates, which is impossible for all lengths.
This is a [Hankel rank](https://arxiv.org/pdf/2009.01217) obstruction for
this representation family.

[The variance search](../conformance/finite/variance.ebo) is given n. It tries
`n^d Var(X)` for d from zero through three. On 39 nonempty words of lengths
one through three over 0,1,−1, with every such suffix and the empty suffix,
the sample ranks including one and n are 10, 10, 5 and 8. At d equal to two
the retained observations are `1, n, D, D0, D1`, where `D = n² Var`, and
`D0, D1` observe D after appending zero or one.

Fit a bilinear law on five independent anchors. Search small linear
combinations with coefficients −1,0,1 whose merge is exactly addition.
Fit a quadratic decoder using ten independent samples. Rational arithmetic
gives

```text
A = n
B = D0 − D  = sum(x²)
C = D1 − D0 = n − 2 sum(x)
D = A B − (A − C)²/4
variance = D/A²
```

The identities follow by expanding `D = n sum(x²) − sum(x)²`. The fitted
law agrees on 1,521 sample concatenations. Both forms pass 12,500 further
checks using words of length five on −3,−1,0,1,2 and all four internal cuts.
No part of this argument licenses subtraction of nearly equal floating-point
numbers without an error analysis.

## Changing the code changes the cost

[The finite encoding probe](../conformance/finite/encoding.ebo) enumerates
all `4^9` four-state multiplication tables with a designated two-sided
identity zero. Exactly 156 are associative, counting isomorphic relabelings.
For each, test all 24 bijective two-bit codes. A local bit can be merged
from the two input bits at that same position alone.

| Maximum local bits over all codes | Zero | One | Two |
| --- | ---: | ---: | ---: |
| All 156 tables | 53 | 93 | 10 |
| 151 admitting a Boolean observer that separates states under two-sided contexts | 48 | 93 | 10 |

Dynamic programming computes minimum **expression tree** gate counts for all
65,536 truth tables of four inputs. Allow binary AND, OR, XOR and free
constants and inputs. Charge the two output trees separately. For 125
tables a different code costs less than the original labels. The saturated
counter has no local bit under any code. Mapping states to `[0,1,3,2]`
reduces its tree cost from nine to eight.

Composition of Boolean functions illustrates a better coordinate system.
Store `f(x) = a x XOR b` using two bits. For g with coefficients c,d the
composition has coefficients `(c AND a, d XOR (c AND b))`. The cost drops from
six gates in the original truth-table trees to three. A separate enumeration
rules out any circuit of at most two gates under any of the codes, even
when gates can be shared. This is a count in a small cost model. It excludes
packing, transport, instruction sets and runtime effects.

A total deterministic k-state merge has a one-hot reference tensor with
one nonzero for each input pair. Combining probability vectors by multiplying
their marginal masses assumes independent draws. For correlated inputs
contract against the joint weights or keep the shared choice axis. Under an
invertible basis change P, the encoder becomes `P E`, the bilinear merge
`P M (P⁻¹ ⊗ P⁻¹)` and the decoder `D ∘ P⁻¹`. The behavior is unchanged in
exact arithmetic. Sparsity, numerical sensitivity and physical cost can change.

**Compiler consequence.** Keep four questions distinct. Is the information
sufficient? Can this representation family express it? Can search find it
within budget? Is the checked implementation worth running on the target?
The first three can sometimes be answered mathematically. The fourth needs
measurements under an actual deployment contract.
