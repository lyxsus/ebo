# Ask Ebo about Ebo

A program can describe a type rule using the same language it uses to describe a family tree. The trick is to make the program itself available as data. The parser supplies facts about the source. An Ebo library decides which types follow.

## Turn a sentence into a graph

```ebo
tree = parseSource("x = 7. x + x == 14.").
root = syntaxRoot(tree).
facts = reflect(tree).
```

`root` identifies the expression being observed. `facts` describes the syntax. Two appearances of `x` have separate source locations and lead to the same definition. The number 14 appears in a literal. The comparison has yet to be evaluated.

## Prove a type

```ebo
...std::logic::prelude.
{ snapshot } = std::rdf.
a:: = <urn:ebo:syntax:>.
types = src::"./logic/types.ebo".
tree = parseSource("x = 7. x + x == 14.").
nodes = snapshot(reflect(tree)).
claim = [syntaxRoot(tree), a::type, a::Bool].
proof = evidenceFor(derive(nodes, types::policy), claim).
checked = verifyEvidence(nodes, types::policy, claim, proof).
```

Both operands of the comparison have integer type, so the result is a Boolean. Change `14` to `15`. The comparison would now return false, but the same type claim still checks. Replace the expression after the definition with `x + x.` and ask which judgment you should request instead.

## What lives in Ebo?

[Inspect the type rules](playground.html#logic/types.ebo) or [open the RDFS module](playground.html#logic/rdfs.ebo). One derives judgments about a scalar program. The other applies six positive schema rules to named RDF terms. [Run both analyses](playground.html#logic/selfhost.ebo) to compare their evidence.

Rust still parses the text, resolves references, executes the rule engine and checks proof steps. Moving a policy into a source file makes its decisions inspectable and reusable. It also makes the correspondence between that file and the intended rules worth testing. The [next chapter](verified-compiler.html) follows the same syntax graph into executable instructions.
