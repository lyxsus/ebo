# When something goes wrong

First distinguish a program that could not run from a program that answered a different question. A parser error, an empty result and a missing proof each call for a different fix.

## The editor flags a token

Read the first diagnostic, then look just to its left. An opening brace can be the place where the parser finally noticed an earlier missing colon. Choose an example and use **Walkthrough** to inspect the repair.

| Symptom | What to check |
| --- | --- |
| Expected an object | [Insert a class colon](playground.html#invalid/colon.ebo). |
| Expected a separator | [Use a semicolon between properties](playground.html#invalid/separator.ebo). |
| Expected a period at a bar | [Decide whether you mean both classes or either](playground.html#invalid/class-union.ebo). |
| Expected a local name | [Use a parameter in a definition](playground.html#invalid/binding.ebo). |
| A capture outside a pattern | [Use the local name directly](playground.html#invalid/capture.ebo). |
| Expected an RDF reference | [Put unknowns in a pattern](playground.html#invalid/graph-hole.ebo). |
| Duplicate output | [List a result column once](playground.html#invalid/outputs.ebo). |
| Chained comparisons | [Write both comparisons and join them](playground.html#invalid/comparison.ebo). |

If a blue label such as `: Snapshot` seems to be in the way, toggle **Types**. It is an inferred hint. An explicit annotation in the actual source stays visible.

## A name cannot be resolved

`M003` means that nothing in scope has this name. When a similar name exists, the message suggests it. When a library declares the name, the message says where. For example `std::nn has no exp. It is in std::math`. If you meant an RDF term, write `::name`.

Check the vocabulary base and the file being imported. A named module exposes specific exports. A misspelling in a fact or a pattern can still create a perfectly valid new identifier and later produce an empty result. [Inspect the assembled names](playground.html#names/defaults.ebo).

The browser reads the bundled project. Open **Project files** and check the relative path from your entry file. The [offline import example](playground.html#queries/remote.ebo) fails on purpose. A missing policy cannot decide that zero people qualify.

For an ambiguous name, use [candidates](functions.html#fn-candidates) to see the competing origins. For a cycle, try [selecting a single grounded binding](playground.html#names/cycle-a.ebo).

## A match returns no rows

If the pattern needs a property that no fact uses, and one with a similar spelling exists, Ebo prints a warning next to the empty result.

```text
[W001] no fact in this graph has the property topc. Did you mean topic?
```

Start from a known fact and add conditions one at a time. This example deliberately spells the same number two ways.

```ebo
:: = <urn:badges:>.
xsd:: = <http://www.w3.org/2001/XMLSchema#>.
g = graph { ada badge "01"^^xsd::integer. }.
lookup(n) = pattern(?who) { ?who badge $n. }.
view = snapshot(g).
number = match(view, lookup(1)).
spelling = match(view, lookup("01"^^xsd::integer)).
```

Only `spelling` returns Ada. Matching a stored RDF term preserves its lexical form. If the spelling looks right, check the graph name, then the inference profile, then which variables are shared across conditions.

## The program reached its memory limit

`M009` names the expression that was running when Ebo passed its limit. Large pattern products and long lists of live arrays are common causes. Add a condition that shares a variable between the two halves of a pattern, or [set a larger limit](cli.html#limit-memory). [Other ways to use less memory](performance.html).

## The result has too many or too few rows

1. Check the header of the pattern. It decides what constitutes one visible answer.
2. Compare rows with witnesses. Several paths can support one row. [Ask for the proof](review.html).
3. If you count papers, count a distinct paper key. With two topics on b1, counting matches gives extra credit for one work.
4. Run [the two join orders](playground.html#queries/witnesses.ebo). Projecting away a hidden requirement too early can make the question easier.

## A check is missing or unexpected

A type hint on an output is a promise about a row. Put a type in the pattern body to require positive membership. [Compare them](playground.html#queries/hints.ebo). Use **Run** to inspect evidence before trying **Run checked**.

For a SHACL report, read the target count first. A clean report can have zero targets. A rule can introduce new targets and reveal missing values. [Trace one case](playground.html#reasoning/targets.ebo).

A solver can return an unfinished expression, a family of solutions or an exhausted search. None means that every candidate was ruled out. [Compare search outcomes](playground.html#math/search.ebo).

## The playground needs a model or a file

Choose the example again to restore its mode and model, or read [how settings work](playground.html#settings-help). Reset discards edits. Copy anything you want to keep first. A large run that exceeds the worker limit can be retried with a smaller input or a single binding.

In the native editor, open the imported document along with the client. Graph-dependent checks may remain deferred until [graph access](install.html) is enabled. The [command line](cli.html) can help isolate a problem from the editor.
