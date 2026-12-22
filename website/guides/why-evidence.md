# Why a row needs its reasons

Two systems agree on the shortlist. One can tell a rejected candidate what went wrong. The other can’t. Whether these systems are interchangeable depends on what you ask next.

## When can I hide a variable?

Consider one paper about graphs and another about logic, written by the same person. If you keep the paper variable until after the join, both topics have to refer to one paper. If you hide it first, the author can supply two.

[Switch between the two readings](patterns.html#one-paper-or-two). Neither is inherently better. They answer different questions. Making outputs explicit gives the person writing the query control over **how long identity must be shared**.

## Why keep witnesses after projection?

A single paper can match two topics. A reading list wants one entry. A report on subject coverage wants both paths. Counting raw matches as papers would unfairly admit someone with just one paper. Keeping only the answer key would make it hard to know whether removing a topic should remove the paper.

A witness records a satisfying assignment, including its hidden variables. A proof describes why its conditions hold. More than one derivation can establish the same fact. Proof paths, assignments and displayed rows are different units. Preserving evidence costs space. A [membership-only plan](execution.html) can sometimes stop earlier than a plan that has to count every witness.

## Why is an annotation a promise?

Imagine an audit of every opted-in reviewer. If adding a type annotation silently eliminated people whose records were incomplete, the audit would hide the very cases it was meant to catch. A body condition is appropriate when the task is to **select** verified researchers. An output annotation asks you to **account for** every selected candidate.

[Remove Cy’s evidence](playground.html#queries/hints.ebo). The inspection path shows what is missing. Checked execution can withhold the result. An unproven promise is not a claim that Cy is unqualified.

## When does absence count?

A reviewer and an author must have no employer in common. An incomplete directory may list none for the reviewer. Treating that omission as clearance can leak a conflict. Refusing all decisions until every fact about every person is known would be impractical.

Ebo lets the caller specify which predicates are complete in a view. A negative check can rely on that boundary. A positive conflict can have direct evidence even without such a guarantee. Remove `employer` from the completeness list in the [shortlist](playground.html#queries/shortlist.ebo) and compare the unresolved exclusions. The caller remains responsible for the truth of that guarantee.

## Why can OWL and SHACL disagree?

An OWL declaration can identify West and Lab as the same organization. A SHACL import contract may permit one RDF term in an employer field. A downstream application still sees two identifiers. Treating them as one by default would hide a real import problem.

The [alias example](playground.html#reasoning/aliases.ebo) compares the asserted graph, the inferred graph and a view that explicitly chooses representatives. The policy gives different answers. Adding knowledge can also create new validation targets. A passing report says something about its selected view and policy, not all possible views.

## Why check a class against a snapshot?

A contact could be a researcher in a grant database and lack evidence in a public directory. A global class check would need an invisible choice about whose facts and rules to trust. `at(view, Researcher)` ties the obligation to a view. The cost is an extra argument, and an old proof may need checking again after an edit.

The same reasoning explains why a type field can count observed values while an existential class restriction needn’t supply a usable identifier. [Inspect an existential promise](playground.html#reasoning/existence.ebo) before using an inferred relationship as an address.

## Why can a solver stop with a question?

One relation can describe many computations. Given 3, squaring is cheap. Given 9, the integer roots include two values. Given a general equation on an infinite domain, a method for finding every satisfying assignment may be unavailable.

A residual preserves the unresolved obligation rather than claiming the answer is empty. That costs the caller another case to handle. It allows a later bound, a larger budget or a concrete input to make progress. [Compare three search outcomes](playground.html#math/search.ebo).

## Why require a seed for recursion?

A cycle can reproduce its own assertion without a starting point. A road from d to itself doesn’t show you can reach d from a. If you accepted any set stable under the traversal operation, gratuitous members could survive indefinitely.

Starting from the smallest set and adding justified consequences selects the least fixed point for supported monotone operations. [Compare a least solution and a fixed-point equation](playground.html#queries/recursion.ebo). The discipline rules out some recursive programs, particularly ones where learning a fact must invalidate an earlier inference in the same cycle.

## Why does a true equation need a guard?

Cancel `x - 1` from `(x² - 1) / (x - 1)` and you get `x + 1`. At 1 the new expression returns 2 while the original divides by zero. Such a rewrite changes where the program is defined.

The [cancellation example](playground.html#compiler/guarded.ebo) proves a conditional law, chooses a direction and keeps the guard until the caller supplies a value. This makes a simplification less automatic. It also gives the caller a checkable reason it was safe on that input.
