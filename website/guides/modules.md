# Imports and exports

To use a neighbor’s function, select it from `src`. To make your own function available, put `pub` on its definition. A private helper keeps working when the public function travels through another module.

## Expand a vocabulary or look up an export

```ebo
people:: = <https://example.org/people/>.
staff = src::"./names/people.ebo".
expanded = people::Researcher.
exported = staff::Researcher.
same = expanded == exported.
```

The result is **true**. [The staff module](playground.html#names/people.ebo) exports that exact identifier. Try spelling `Researcher` as `Reseacher` on the `expanded` line. An open vocabulary forms a new name. On the `exported` line the same typo gives a missing export.

## Avoid guessing which name won

```ebo
{ candidates, mergeExports, moduleOf } = std::prelude.
a = src::"./names/people.ebo".
b = moduleOf("Researcher", <urn:other:Researcher>).
both = mergeExports([a, b]).
options = candidates(both, "Researcher").
```

There are **two candidates**. Qualify the choice as `a::Researcher` or `b::Researcher`. A local explicit binding takes priority over a spread. If two spreads supply different declarations for the same name, using that name without qualification fails. Reordering the spreads cannot resolve it. Two paths to the same declaration in the same module instance count once. [Try the collision example](playground.html#names/collisions.ebo).

## Capture a parameter in a pattern

```ebo
{ snapshot, match } = std::rdf.
:: = <urn:town:>.
s = snapshot(graph { cafe street park. shop street hill. }).
on(streetName) = pattern(?place) {
    ?place street $streetName.
}.
places = match(s, on(::park)).
```

The answer is **cafe**. `?place` asks the graph for a value. `$streetName` uses the function argument. A bare `streetName` in a fact could mean a vocabulary term, so Ebo requires you to [make the capture explicit](why-code.html#why-three-kinds-of-name).

## Price a cart in three files

Download these files into one directory, or open [the complete checkout](playground.html#shop/checkout.ebo) and use **Project files** to edit its dependencies. Each inline editor starts with a fresh copy of its dependencies.

**1. Write a small public API in `shipping.ebo`.** Only `delivery` is public. The threshold, helper and sample stay private. The sample tests an order exactly at the free shipping threshold.

```ebo-file
shop/shipping.ebo
```

**2. Collect the names your team needs in `prelude.ebo`.** The first two declarations forward selected names. The last exposes a nested namespace. Both ways of calling `delivery` share the same implementation.

```ebo-file
shop/prelude.ebo
```

**3. Open the prelude in `checkout.ebo`.** A spread introduces public names into local scope. Each item contributes its own line total.

```ebo-file
shop/checkout.ebo
```

The total is **5150 cents**. Change the pen quantity from three to four. The cart now qualifies for free delivery and costs **5100 cents**. Adding a pen saves 50 cents.

```sh
ebo run --checked --offline --select result checkout.ebo
```

Replace `delivery(subtotal, false)` with `rates::delivery(subtotal, false)`. You get the same answer. Trying `rates::threshold` fails. Changing the projection to expose a private name also fails.

## Document a module and query the answer

Put `#` lines directly above a definition to describe it. A lone `#` starts a new paragraph, and indentation after the first space is kept for examples and lists. A comment at the top of the file, followed by a blank line, describes the whole module.

```text
# Prices for a small shop. Amounts are cents.

# Add up a cart.
#
#     total([250, 100])
pub total(prices) = sum(prices).
```

Editors show these comments when you point at a name. `reflect` returns them as an ordinary graph, for one of your modules, for a single function or for the standard library.

```text
{ reflect } = std::logic.
{ snapshot, match } = std::rdf.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
ebo:: = <urn:ebo:doc:>.
csv = pattern(?signature, ?comment) {
    <urn:ebo:std:csv#toCsv> ebo::signature ?signature.
    <urn:ebo:std:csv#toCsv> rdfs::comment ?comment.
}.
answer = match(snapshot(reflect(std)), csv).
```

There is **one row**. [List every text function](playground.html#queries/library-names.ebo) with the same query.

Your own code gives more. Use `reflect(src::shipping)` for a sibling file, `reflect(self)` for the file you are in and `reflect(src)` for every file the program links. Nothing runs to produce these facts. Private definitions are included.

| Fact | Meaning |
| --- | --- |
| `ebo::exports` | The file makes this definition public. |
| `ebo::imports` | The file links another file. |
| `ebo::uses` | The definition mentions another definition or a standard name. |
| `ebo::calls` | The definition calls it directly. |
| `ebo::requests` | The definition can reach a request that only the host answers, such as `load`, through any chain of uses. |
| `ebo::type`, `ebo::returns` | The kind of a value, or of a function’s result, where Ebo knows it without running. |

A function that arrives as an argument is unknown until the program runs, so what it calls is missing here. [Find the functions that call `replace` and have no comment](playground.html#queries/program-map.ebo).

## Choose an import form

| Intent | Spelling |
| --- | --- |
| Give a sibling a local name | `fees = src::shipping.` |
| Bind one name from the sibling | `{ delivery } = src::shipping.` |
| Use an exact filename | `fees = src::"./shipping.ebo".` |
| Select names without opening them | `fees = src::shipping::{delivery}.` |
| Open a namespace privately | `...src::prelude.` |
| Open only selected names | `...std::diff::{gradient, jvp}.` |
| Publish existing local names | `pub { fees, delivery }.` |
| Forward a single declaration | `pub { delivery } = src::shipping.` |
| Forward a selected set at this level | `pub ...src::shipping::{delivery}.` |
| Rename the exported function | `pub quote = src::shipping::delivery.` |
| Publish a nested namespace | `pub rates = src::shipping::{delivery}.` |

`{ delivery } = ns.` is an explicit local binding. `...ns::{delivery}.` contributes a spread candidate. That distinction matters when another declaration has the same name. See [the standard library](std.html) for the available names.

## Know what a dependency can do

`src::shipping::delivery` finds a sibling called `shipping` and selects its public function `delivery`. To reach a file inside a directory use `src::"./shop/shipping.ebo"` relative to the declaring file or `project::shop::shipping` from the project root. `packages` names pinned dependencies. [Packages and preludes](packages.html) explains HTTPS sources, aliases and offline replay. An import alone grants no permission to make an observation. Use `dataset(resource)` for static RDF, `exports(resource)` for the public API and `syntax(resource)` for source structure.

Two references to the same module can share a blank node. A fresh instance can have the same shape without sharing that node. [Compare shared and fresh instances](playground.html#names/instances.ebo) or [follow a circular re-export](playground.html#names/cycle-a.ebo).

## Read an older file

Edition 2027 uses private bindings and explicit imports. Standalone files using the new forms opt into explicit resolution. In older files you may see `lib = import("./shipping.ebo").` or `import {delivery} from "./shipping.ebo".`. When migrating, first mark the supplier’s public declarations with `pub`. Switch the caller to `src` and import any standard names it uses. A legacy file can still rely on implicit exports and built-ins.

## Export RDF names from a complete document

Save this entire document as `people.ebo`.

```text
bo: Researcher.
```

In `review.ebo` beside it, write

```text
...std::prelude.
...std::rdf::prelude.
people = src::people.
pub ...people::{bo, Researcher}.
pub subject = people::bo.
pub same = people::("Researcher") == exports(people)::Researcher.
pub facts = dataset(people).
```

Run `ebo run --checked --select same review.ebo`. The result is true. A misspelling such as `people::Reseacher` fails. Only local identifiers found in static asserted triples or graph names are available this way. Predicates, classes and objects count too. Blank nodes, foreign vocabulary terms, patterns and graph-valued definitions do not create public names. Keep a shape and an asserted class under different names to avoid an ambiguous export.

Ordinary bindings in explicit modules still require `pub`. Opening a namespace imports names. Reading the static dataset requires access to the source. Neither grants permission to execute its program. Use an explicit vocabulary to construct arbitrary IRIs, including names absent from the data.

## Give every clone the same identity

Without a declaration, Ebo removes any fragment from the logical resource IRI and appends `#`. The RDF spellings `bo` and `::bo` then identify the same subject. A standalone file gets an escaped absolute file URL. Moving it changes its terms. Exporting those IRIs can reveal a username or directory. A URL resource uses its logical URL. In-memory hosts can supply a resource identity, otherwise generated identifiers are temporary.

For stable public names, use a package base in `package.ebo`.

```text
:: = <https://example.org/library/>.
project: Package { name "library"; version "1.0.0"; edition "2027"; entry "review.ebo" }.
```

In the [complete package](https://github.com/lyxsus/ebo/tree/main/integration/identity), move `people.ebo` into `models/` and use `people = src::"./models/people.ebo".`. Bo becomes `<https://example.org/library/models/people.ebo#bo>`. Import aliases preserve the defining resource. Blank nodes retain their separate load scope. Run `ebo package fetch review.ebo` when the manifest changes.

The legacy manifest vocabulary `ebo:project/` keeps local file identities. A package base must end in `/`. Inside an ordinary module, a declaration like `:: = <urn:staff:>.` overrides the derived namespace verbatim and makes Bo `<urn:staff:bo>`. Preserve existing declarations when migrating to keep stored terms stable.
