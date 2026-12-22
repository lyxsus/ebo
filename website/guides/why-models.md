# Why models need more than numbers

A model can give the wrong answer while every array has the right shape. Start with the smallest possible example. Two topic counts arrive in the opposite order to the weights.

## Why carry axis names?

If a table stores maps first and music second, a consumer trained on music first will quietly swap their meanings. The arithmetic still works. A length check cannot detect the reversal.

[Aligning by key](playground.html#neural/axes.ebo) makes the intended pairing explicit. Key lists, spaces and revisions cost bytes. Two parties can agree on an ordering once and reuse it, provided the agreement is still valid when a message arrives.

## Why can a model reorder but never admit?

A reviewer can have impressive scores and still have a conflict. Mixing conflict checks into one numerical score would leave room for another feature to compensate for the conflict. The [shortlist](live.html) therefore computes eligibility first. Only the remaining keys are candidates for ranking.

A rejected score batch still leaves the eligible list. Showing it in key order gives a deterministic result while the model is unavailable. It loses the preferred ranking but preserves the policy and the identity of each card.

## Why are scores and assertions different?

A score depends on a model revision, input, context and sometimes a random choice. A reader may want to examine a suggestion, reject it, or compare it with another model before updating a graph.

A [hypothesis record](playground.html#ui/hypotheses.ebo) can keep the proposed statement and confidence together. Explicit approval and a live permission check are separate steps. Otherwise a model could create new input facts for its own next pass just by making a prediction.

## Why share some computations and repeat others?

Two reviewers might have identical input rows. You can send that row once if the receiver also knows which output positions to reconstruct. On the way back, gradients must accumulate from every use. [Try gathering and scattering](playground.html#neural/routing.ebo).

Random choices have another twist. Using one sampled function twice preserves a correlation. Sampling twice independently loses it. The [two-coin example](playground.html#neural/shared-choice.ebo) has identical averages for a single call and different answers after two. The program needs to say which choice is shared.

## Why ask for backward behavior?

A model used only for display needs a forward value. A learning loop also depends on how the value changes with its inputs. An operation can preserve a value and deliberately stop a gradient through one use.

[Compare two zero-valued functions](playground.html#neural/backward.ebo). They give identical scores and different updates. Testing both signatures costs more than a score check. Omitting the backward check would allow a replacement that changes training.

## Why specify arithmetic and tolerance?

A derivation over exact numbers can change meaning after rounding. Accumulating a small value between two large, opposite values can erase the middle term. [Compare two precisions](playground.html#compiler/plans.ebo) before choosing a tolerance.

An error bound is part of the caller’s requirements. Picking one after inspecting the error would make almost any result defensible. Even an accepted numerical error can change a later threshold decision. Check the decision separately when it matters.

## Why use more than one physical representation?

A sparse graph can be cheap to traverse through an index. A dense batch of small numeric rows can suit a matrix kernel. A bitmap can answer a membership question quickly yet lose which facts supported it. Conversion, data movement and verification all cost something.

Ebo can compare [specific execution plans](planning.html). A work estimate is evidence about a cost model. To decide whether a plan is faster on a given machine you still need a measurement there, including transfers and setup.

## Why can a smaller message fail tomorrow?

A weighted mean and a total weight suffice for one exact forward merge of compatible, disjoint pools. They do not identify every token needed for arbitrary deletion, a different query or a backward pass. [Try the top-two counterexample](playground.html#neural/top-two.ebo).

The same issue appears in [mutable indexes](representation.html). State what can be observed, which changes are allowed and what counts as an acceptable result before asking the compiler to discard information.
## Why distinguish a packed field from a number?

The integer 3 can occupy two bits, one byte or a whole machine word. Its mathematical value cannot tell a reader where the next field begins. If a sender packs four two-bit values into `e4`, a receiver who reads a single unsigned byte gets 228. Both readings are possible until the two parties agree on a layout.

[Binary values](binary.html) carry a shape and a type. Packing saves space on short, repeated fields. It also gives the reader work to do at a byte boundary. An index, conversion or layout description can cost more than a tiny payload. [Compare the actual record sizes](packing.html) before choosing a representation.

## Why does an attention cache belong to one request?

Read the last token of a sentence after changing the first. The last token may be identical, yet its attention now has a different history. A stale cached row can make the next prediction depend on a sentence nobody supplied.

[Cached decoding](transformers.html#reuse-a-prefix) saves keys and values for a fixed prefix and weights, and keeps the next token’s original position. This trades memory for repeated computation. For a short input the setup may cost more than repeating the whole pass. Reusing a cache across requests would need a separate check that the relevant history and numerical settings still agree.

## Why keep the sampling seed in the input?

Consider four equal scores. A greedy decoder always chooses the lowest ID. Sampling lets the model choose another ID, which changes the prefix and potentially every later decision. An implicit random generator could make a test pass or fail based on what ran just before it.

The [sampling example](playground.html#ref/sampling) uses a seed and an explicit candidate policy. The native loop advances the seed with the step. Recording both helps readers reproduce a draw. A seed cannot compensate for different scores, a changed token order or another sampling strategy.
