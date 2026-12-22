# Why reading, proving and running are separate

A system can receive a perfectly valid graph describing a model, a program or an action. That leaves three questions. What does it say? Is the claim justified? Who can act on it?

## Why keep descriptions inert?

Imagine indexing a thousand functions to find those that accept integers. If reading a function ran its body, indexing would need access to every file and service any of them could touch. Even a well-behaved function could be expensive or wait for an input that the indexer doesn’t have.

An [encoded function](playground.html#math/exchange.ebo) therefore keeps its body, parameters, captured inputs and dependencies inspectable. A host must supply an evaluation operation and any required capabilities. The extra step lets a documentation tool, a receiver and an evaluator share the same representation.

The cost is real. A portable description covers only the expressions and values that its version can encode. A closure over an open file needs a separate resource agreement.

## Why keep immutable snapshots?

Suppose one read finds two papers for Bo. A second read finds their topics after a correction. Combining those reads can produce a story that was never true at any one time.

A snapshot lets the question, features and explanation name a common revision. A change yields another view, leaving the first available for comparison. Implementations can share unchanged storage. They still have to account for the cost of history, invalidation and keeping old evidence alive.

[Remove a topic](playground.html#queries/live.ebo) and compare the row change with the proof change. A cache keyed only by visible rows would miss the first update.

## Why does a click need an identity?

A user can click twice on purpose. A network can also deliver one click twice. Comparing the payloads alone cannot tell these apart. Give the logical action an identity and give each delivery attempt a separate one.

Preview and dispatch do different jobs. Cancellation before sending can prevent work. Cancellation after sending cannot tell you whether a receiver already committed it. The [local action model](interactive.html) rechecks authority, revision and eligibility and can return a recorded receipt. A general network needs additional coordination and recovery guarantees.

## Why check a proof again?

If a search procedure could declare its own answer correct, a bug in the search would also decide what counts as evidence. A separate checker can reject a plausible proof that cites the wrong graph or gives a conclusion without its premises.

A [positive certificate](proofs.html) can establish a particular claim using a finite set of steps. It does not by itself account for every answer the search may have missed. A negative claim needs its own justification, such as exhaustion of a declared finite space.

The checker still relies on how the expected question and inputs are supplied. Making its logical rules small helps review. It does not remove trust in decoding, execution or the surrounding host.

## Why can the compiler propose rules?

A frequent sequence of inference steps suggests a shortcut. Learning it from examples can be useful, including when the proposal mechanism is imperfect. The deciding question is whether the shortcut follows from the [declared theory](rule-discovery.html).

A rule can fit every training example by using a correlated label. An independent check must be able to reject it. If an approved shortcut preserves membership alone, a caller asking for all derivations still needs the original proof paths.

## Why keep a reference route?

A plan can be valid for a precisely described set of edits and fail just outside it. Rather than making that boundary invisible, Ebo records the scope and checks it on use. [An out-of-scope edit](playground.html#compiler/execute.ebo) can trigger the reference calculation.

Fallback has a cost. A host must keep the required inputs and a way to perform the original calculation. If it lacks those inputs or permission, it must report the missing requirement. Correctness alone cannot create access.

## Why is only part of Ebo written in Ebo?

Reflecting syntax into RDF makes analysis and emission rules queryable. It also gives you more intermediate data than a direct parser needs. That trade pays off when a reader wants to inspect, replace or prove something about the compiler.

The [scalar compiler](verified-compiler.html) demonstrates the approach on a small language with a clear checking story. Parsing, independent verification, primitive arithmetic, host access and execution still have concrete implementations outside those rules. Extending the language means spelling out which new observations and checks are needed.
## Why does a skill need an independent caller?

A package can report which files it contains. A different package could report a different, internally consistent set of files. Comparing the archive with an identifier chosen by the caller tells you whether it is the intended one.

The caller also supplies the operation bank. Reordering its rows changes the meaning of the same operation IDs. The [skill replay](skills.html) checks this boundary and follows a whole input sequence so an error in the next state cannot hide behind a correct first output. Keeping these inputs separate makes replay more involved, but it makes the assumptions inspectable.

## Why can a larger table be the better choice?

Storing a precomputed selection can replace several reads with one. If a program runs once, constructing and keeping that selection may waste more work than it saves. If the same cases return thousands of times, repeated reads can dominate the cost instead.

[Try two different reuse forecasts](packing.html#choose-a-budget). Each candidate must reproduce the answers before cost can decide between them. The forecast predicts indexed reads within a byte budget. It leaves latency and device-specific costs for a separate measurement.
