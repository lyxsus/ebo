# Pick an index for the edits you allow

A library has four branches. You only want to show how many a reader has joined. A count fits that display beautifully. Does it also let the reader join another branch without double counting?

## Find two inputs that expose the problem

```ebo
:: = <urn:branch:>.
branches = [west, east, north, lab].
today = represent(branches, observe: ["size"],
                  complete: true, edits: "snapshot").
live = represent(branches, observe: ["size"],
                 complete: true, edits: "mutable").
test = distinguish(live, [west], [east]).
```

Both readers have one branch today. Add West to both lists. One size remains 1 and the other becomes 2. The snapshot observer only needs five possible answers, zero through four. With these allowed changes, sixteen different sets have to stay distinguishable.

## Apply a change to the right revision

```ebo
:: = <urn:branch:>.
plan = represent([west, east, north, lab],
    observe: ["size"], complete: true, edits: "mutable").
start = buildIndex(plan, [west, west]).
later = updateIndex(start, [["add", north]],
                    base: indexRevision(start)).
sizes = [size(start), size(later)].
checked = verifyIndex(later, [north, west]).
```

The duplicate West collapses. The sizes are `[1, 2]` and the index checks against a fresh set. Try adding West again instead. The answer stays 1. The operation still advances the revision, so an earlier base can become stale without a visible change.

## Compare physical choices

A small number of logical states does not automatically mean a small file. A decoder may need a table. A predictor may need exact corrections. An unresolved computation may need later access to the data. The [index comparison](playground.html#compiler/represent.ebo) accounts for what has to travel with the chosen layout.

[Track the review policy](playground.html#compiler/retain.ebo) to see the same issue with evidence and exclusions. For missing knowledge, `complete: false` lets a report show a lower bound without claiming an exact size.
