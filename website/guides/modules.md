# Use a name from another file

Two teams both use the word Researcher. One means an identifier in a public vocabulary. The other means a definition in a local module. You need to know which before correcting a typo.

## Expand a vocabulary or look up an export

```ebo
people:: = <https://example.org/people/>.
staff = import("./names/people.ebo").
expanded = people::Researcher.
exported = staff::Researcher.
same = expanded == exported.
```

The result is **true** because [the staff module](playground.html#names/people.ebo) exports that exact identifier. Try spelling `Researcher` as `Reseacher` on the `expanded` line. An open vocabulary can form a new name. Try the same typo on the `exported` line. A module can only return something it exports.

`::` selects a name. The value on the left decides how to look it up. An imported value keeps its identity even if you give the module a new local name.

## Avoid guessing which name won

```ebo
a = import("./names/people.ebo").
b = moduleOf("Researcher", <urn:other:Researcher>).
both = mergeExports([a, b]).
options = candidates(both, "Researcher").
```

There are **two candidates**. Choosing the last import would make reordering the file change the meaning of a query. Use `a::Researcher` or `b::Researcher` to select one. [Compare a collision with two paths to one value](playground.html#names/collisions.ebo).

## Capture a parameter in a pattern

```ebo
:: = <urn:town:>.
s = snapshot(graph { cafe street park. shop street hill. }).
on(streetName) = pattern(?place) {
    ?place street $streetName.
}.
places = match(s, on(park)).
```

The answer is **cafe**. `?place` asks the graph for a value. `$streetName` uses the function argument. A bare `streetName` in a fact could mean a vocabulary term, so Ebo requires you to [make the capture explicit](why-code.html#why-three-kinds-of-name).

## Know what a dependency can do

`load` reads data. `import` links code. Paths resolve relative to the file making the request. In the browser, both use bundled project files. In the native CLI, [project boundaries and pins](#where-sources-come-from) govern external dependencies.

Importing the same module twice can share a blank node. A fresh instance can have the same shape without sharing that node. [Compare shared and fresh imports](playground.html#names/instances.ebo). For loops, [open a circular pair](playground.html#names/cycle-a.ebo) and inspect why one grounded export resolves while a pair of empty aliases cannot.
