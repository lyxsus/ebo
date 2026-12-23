# Keep a decision available when a worker stops

The review policy allows eight particular facts to vary. Three workers can each keep six yes-or-no values. The result should survive any one worker going offline. Which worker needs a copy of which fact?

## Preview a placement

```ebo
{ place, preview, answer } = std::discovery.
:: = <https://example.org/review/>.
plans = src::"./compiler/execute.ebo".
sites = [[::east, 63, 6, 2, 2],
         [::west, 255, 6, 5, 1],
         [::north, 255, 6, 4, 2]].
plan = place(plans::decide, sites, replicas: 2, failures: 1).
allOnline = preview(plan, plans::ctx).
oneOffline = preview(plan, plans::ctx, offline: [::west]).
answerSame = answer(allOnline) == answer(oneOffline).
```

Each row names a site, which facts it may hold, its capacity, the cost of a request and the cost per bit. The masks 63 and 255 permit the first six facts and all eight respectively. The plan gets to choose a placement within these limits.

Both previews accept Bo. The modeled cost rises from 19 to 24 when West is unavailable. Try replacing `plans::ctx` in the second call with `plans::short`. You are now asking about a different graph. Extra copies cannot restore the missing paper.

## Keep two questions separate

**Can the workers answer?** Copies and capacity matter. The planner checks the allowed failures and chooses a route for each case it can cover.

**May they answer?** The host supplies the actual permissions. Adding a site to this program cannot grant access to a graph. A preview in the browser runs entirely in memory.

## Rehearse a restart locally

The [native walkthrough](#try-it) launches local processes, pauses after two replies and resumes the read. A second resume reuses the completed result. Changing the snapshot under the same journal should fail. Otherwise a result might silently combine facts that never existed together.

This is a bounded simulation and local worker protocol. For the checks on individual messages, see [transport and recovery](#local-transport-and-recovery).
