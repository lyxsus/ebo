# Why the punctuation matters

Try deleting a colon or changing a comma to a period. Sometimes the parser catches the error. Sometimes you’ve written another valid program. The design has to balance readable facts against detecting the mistakes that change their meaning.

## Why braces and periods?

A record pasted into a chat, stored on one line or reformatted by an editor should have the same grouping. Braces delimit structure and a period ends a statement, much like a sentence. This costs a final character per statement. In return the parser needn’t guess whether a new line continues an expression.

Whitespace still separates tokens. `a::b` is one qualified name. `a ::b ::c.` can be a three-term statement. A newline inside a line comment ends that comment.

## Why not just use spaces?

`bo { employer lab west north }.` could mean two properties, three employers, or a missing comma. If whitespace alone separated fields, a typo could produce a plausible new fact. The parser asks for a comma between values and a semicolon between properties.

```ebo dataset
:: = <urn:team:>.
bo: Researcher, Reviewer { employer lab, west; topic graphs }.
```

Try replacing the class comma with a period. The file still parses, but now `Reviewer` is the subject of a second statement. A grammar can reject ambiguity. It cannot know whether the second subject was intended. A [shape](validation.html) or a test about Bo’s jobs can catch a change like this.

## Why distinguish a colon from two colons?

A class assertion needs to work with no spaces, as in `bo:Researcher.` If a single colon also qualified an identifier, the reader would have to decide whether that was a statement or a name. A double colon makes `org::Researcher` one name in every context. In a declaration `org:: = <urn:org:>.` it introduces the name source itself.

A single colon still has several local readings. The containing form tells you which. In a fact it states membership, on a definition it declares a contract, and in a call it labels an argument. [Compare the forms](syntax.html).

## Why three kinds of name?

```ebo
:: = <urn:books:>.
library = graph { atlas topic music. }.
by(subject) = pattern(?book) { ?book topic $subject. }.
books = match(snapshot(library), by(music)).
```

`topic` names a property. `?book` asks the matcher to bind a value. `$subject` brings a known parameter into the pattern. Change `$subject` to `?subject` and call `by(maps)`. The argument stops constraining the match.

Explicit capture adds a character. It prevents an unrelated new local binding from silently turning a fact into a parameter reference. In an expression, write `::name` for the identifier. A bare name there always refers to a definition, so a typing mistake cannot become a new identifier. [Explore shadowing](playground.html#names/shadow.ebo).

## Why two equals signs?

`price = 7.` defines a binding. `?price == 7` is a condition that can combine with other conditions. If the same syntax did both jobs, a solver could accidentally introduce a name when you were asking about an unknown.

The left side of a definition already indicates the binding, so it needs no `let`. `f(x) = x + 1.` uses the same spelling as a call but occurs before the defining equals sign. This keeps definitions short. It also rules out general expressions as binders. [Repair an invalid binder](playground.html#invalid/binding.ebo).

## Why use the same expression syntax for types?

Consider a label that can be an integer or a string. A different field might allow a timestamp or a string. Rather than add a special type template language, Ebo can pass a type to a function.

```ebo
orText(t: Type): Type = t | String.
Code = orText(Int).
label: Code = 7.
```

Using ordinary functions makes a reusable type easy to write. It doesn’t make every check a compile-time decision. Membership can depend on a snapshot or an unresolved parameter. The tools need to tell you which obligations remain deferred.

## Why reuse operators?

A shared idea removes one piece of syntax. `A & B` asks for both requirements in a type expression, combines conditions in a solver, and joins matching patterns on common columns. That is convenient until you forget what the operands are. A join can multiply witnesses even if the keys stay fixed.

Use an explicit name for the intermediate value and [inspect its kind](expressions.html). Parenthesize combinations of equality and intersection. `(A & B) == A` compares an intersection, while `A & B == A` compares B first. Chained comparisons are refused to avoid treating an intermediate Boolean as a number.

## Why give modules and vocabularies the same selector?

Both answer a request for a name. A vocabulary can construct an identifier. A module returns a declared export. A dynamic key, `ns::(key)`, makes the difference visible at runtime. [Try both](modules.html).

Silently resolving a collision by import order would make reordering dependencies change meaning. Identical terms can keep multiple origins. Different terms remain candidates until you disambiguate. Registering exports before following references lets a grounded [cycle](playground.html#names/cycle-a.ebo) resolve. An ungrounded cycle still has no value to supply.

## Why bind the graph before following a property?

A module export can be unique. An employer relationship can have zero, one or many values depending on the graph, revision and inference rules. Treating `bo::employer` as a scalar would need an implicit graph and a policy for choosing among results. Write `self[::bo]::employer` to follow the property in the defining resource. The result is a [graph path](paths.html) that retains its revision, endpoints and evidence. Use `unique` when you require one value or a [pattern](playground.html#names/traversal.ebo) to match several properties together.
