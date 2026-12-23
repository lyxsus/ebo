# The standard library

Every built-in function has at least one import path. Follow a branch below to its exports, or [search by name](#find-an-export). The directory comes from the linker used by this playground.

<!--std-tree-->

## Find an export

Try `gradient`. `std::diff` declares it. Every name has one home like this, so there is one path to look up. Select a function to see its signature, copy an import or run its example. Plain labels are types.

<!--std-directory-->

## Bring a name into scope

Use the full path for one call. Give a namespace a shorter name for repeated calls. Use braces to import individual names when the name itself reads well.

```ebo
{ Int } = std::types.
{ map, sum } = std::prelude.
stats = std::math.
square(x: Int) = x * x.
total = sum(map(square, [3, 4])).
result = [total, stats::sqrt(total), std::math::sqrt(total)].
```

The sum is 25. Both square roots are 5. The two `sqrt` calls resolve to one declaration. `stats` is a local name and the caller can choose a different alias.

## Make a prelude for your team

A prelude is a namespace that collects useful names. `...` opens it. `pub` controls what the next caller can see. Here the team exposes a derivative and a cost function without exporting the cost function’s helper.

```ebo
tools = {
    { square } = std::math.
    pub { gradient } = std::diff.
    pub cost(x) = square(x - 3).
}.
...tools.
price = cost(5).
slope = gradient(cost, 5).
```

The result is 4 for both the price and its slope. Change the input to 2 in both calls. The price becomes 1 and the slope becomes −2. `tools::square` stays private.

Each subject namespace also has a `prelude`. It opens the namespace together with the names that programs in that area usually need. `...std::nn::prelude.` brings the layers of `std::nn`, `exp` and `sqrt` from `std::math`, `gradient` from `std::diff` and `reshape` from `std::tensor`. A prelude repeats a declaration and never changes it. `std::types` has no prelude, and `std::prelude` is the general one.

Ask for a name in the wrong place and Ebo points to the right one:

```text
std::nn has no exp. It is in std::math
```

## Other roots

| Path | What it selects |
| --- | --- |
| `src::metrics` | A sibling of the source that contains the expression |
| `project::metrics` | A resource relative to the project root |
| `packages::rules` | A declared package dependency called `rules` |
| [`host::observe`](#host) | A typed request that still needs a host grant |
| `self` | The defining resource, even when someone re-exports its function |

`project` also names the RDF projection function. Use `std::rdf::project(p, ?x)` for a pattern `p`, or open `...std::rdf::{project}.` to call `project` directly. The `project` root is reserved, so an explicit local binding named `project` is rejected.

See [imports and exports](modules.html) for a working three-file checkout, [packages](packages.html) for pins and versions, and [the function reference](functions.html) for call signatures.

## A source library for small collections

The [collection module](https://github.com/lyxsus/ebo/blob/main/integration/general/stdlib/collections.ebo) uses ordinary Ebo exports. Import it with `c = src::"./stdlib/collections.ebo".` from its parent folder. Use `ebo package std stdlib` to install the embedded sources into a new folder. `ebo new` includes this folder automatically. Open `...src::"./stdlib/prelude.ebo".` for the standard prelude plus collections, stats and result modules. See [portable data examples](https://github.com/lyxsus/ebo/blob/main/integration/general/formats.ebo) for Unicode, JSON, CSV and regex calls.

```sh
cd integration/general
ebo apply ledger.ebo balance @orders.json
ebo apply ledger.ebo alerts @orders.json
```

`@file.json` gives one argument. For a UTF-8 text file use `@file.txt` to pass a list of lines, or `@file.jsonl` for one list of parsed rows. Files are explicit caller inputs. The ledger sums integer cents and keeps the first occurrence of each overdue account. Filtering and deduplication make a new list each time. Appending to a list with `concat` reuses its storage, so a loop can build a long one.
