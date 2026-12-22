# Glossary

Start with the word that stopped you. The examples here use one paper, b1, by a reviewer named Bo. The paper covers both graphs and logic.

## Facts and identity

**RDF** is a model for recording relationships as triples. In `b1 author bo.` the subject is b1, the predicate is author and the object is Bo. A property is the relation named by a predicate.

**IRI** is an identifier such as `<urn:paper:b1>`. A vocabulary supplies a common beginning for many identifiers. A module supplies named exports. [Names and modules](modules.html) shows how to select either.

**Literal** means a value written with its spelling and datatype or language information. **Blank node** means a resource without a global name. Its local label only has meaning within its scope.

**Graph** means a set of triples. A **dataset** contains a default graph and possibly named graphs. A **triple term** lets you talk about a statement. A **reifier** identifies the thing that refers to that statement, such as a claim with a source. [Compare two sources](playground.html#data/sources.ebo).

## Questions and evidence

**Pattern** describes what has to match. A **variable** such as `?w` can take a value. A **binding** associates a name with a value. For example, the paper can supply `?w = b1`.

**Join** combines compatible bindings. **Projection** chooses the visible columns. A **key** identifies a result in those columns. A **witness** is a way to satisfy the pattern, including any hidden choices. Bo and b1 can be one key with two topic witnesses.

**Evidence** records why an answer holds. An **assertion** is a supplied fact. A **derivation** gives the steps from facts and rules to a conclusion. A **certificate** packages evidence for checking. [Trace an answer](review.html) or [replay a proof](proofs.html).

## Views and rules

**Snapshot** fixes the data and relevant options for a question. A **revision** distinguishes versions of a view. A **watch** carries a result from one revision to the next, recording changes in rows or reasons.

**Inference profile** selects which rules can add consequences. RDFS covers schema relations such as subclasses. Ebo’s OWL profile adds selected rules such as inverse properties. **Closure** is what you get after applying the selected rules until no further facts follow.

**Shape** describes conditions to check on a record. SHACL is a language for such shapes. A **target** is a node selected for checking. A **violation** records a failed requirement for a target. A report with zero targets deserves a second look. [Try it](playground.html#reasoning/targets.ebo).

**Completeness** is a promise about which relevant facts are all present. **Unknown** means available evidence fails to establish an answer. **Residual** means an unfinished computation or obligation that a caller can inspect or continue.

## Programs and models

**Reduction** simplifies an expression using available information. **Constraint** states a condition on possible values. A **solver** searches for values that meet those conditions. A **fixed point** is a value that one more step leaves unchanged.

**Axis** gives meaning and order to positions. A **tensor** is an array indexed along one or more axes. A **contraction** combines matching positions and aggregates over a shared axis. [Count paths through papers](planning.html).

**Frame** pairs numerical data with context such as axis keys and model revision. A **gradient** describes sensitivity to an input or parameter. A **pullback** carries a signal backward through a computation. [Try a model](neural.html).

**Observation** is something a caller can tell apart, such as a row count, a supporting fact or a score. **Substitution** replaces one implementation with another while preserving required observations under permitted changes. **Fallback** uses the reference calculation when a shortcut’s conditions fail.

**Host** is the environment supplying files, models or permission to perform an action. An **intent** describes a proposed action. A **receipt** records what happened when the host handled it. [Follow a click](interactive.html).
## From tokens to scores

A **token** is one unit of a sequence. A **tokenizer** maps text to a list of integer IDs. A **logit** is a raw score. **Softmax** turns a row of logits into probabilities that sum to one. A **greedy decoder** chooses the highest score, while a **sampler** can choose another ID. [Try four tied scores](transformers.html#choose-the-next-id).

**Prefill** processes an initial sequence. A **KV cache** keeps attention keys and values so the next step can use the earlier positions. A **checkpoint** holds a model’s parameters. **Quantization** replaces selected values with a smaller set of representable numbers. [Compare two precision settings](transformers.html#trade-precision-for-storage).

A **skill** is a package containing a program, its resources and a contract that can be checked. The first supported profile controls **gathers**, which read input positions listed by an index. A **bank** is the caller’s collection of those operations. [Follow a single choice](skills.html#follow-one-event).
