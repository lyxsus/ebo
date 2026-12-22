# Replace work with a lookup

A light switch has two states and two signals. Press flips the state. Hold leaves it alone. Four cases are small enough to check by hand. The table builder applies the same idea to a controller with 64 cases.

## Give the table a contract

```ebo
:: = <https://example.org/toggle/>.
rows = [[off, press, on], [off, hold, off],
        [on, press, off], [on, hold, on]].
inputs = [[off, on], [press, hold]].
t = discoverTable(rows, inputs, [[off, on]]).
answer = lookup(t, [off, press]).
agrees = verifyTable(t, rows).
bytes = toHex(tableBytes(t)).
```

The first two cells of a row form the key. The last cell is its result. `answer` is a one-element list containing `on`. The ordered domains let the table store each answer as 0 or 1. Four answers fit in the low four bits of `09`. Decoding also needs the order of the domains.

**Break it deliberately.** Delete the last row. Ebo has no answer for `on` and `hold`. Restore it, then add `[off, press, off]`. Now it has two contradictory answers for one key. Either problem prevents compilation.

<!--visual:toggle-->

The [RDF version](playground.html#binary/lookup.ebo) has five witnesses for four answers. Two records agree on the first transition. The packed table answers the switch question. Ask `why` on the source rows to learn who recorded it. After an edit, verify or rebuild the table.

## Compose a route

```ebo
bank = UInt2[[2, 0, 3, 1], [1, 1, 0, 2], [3, 0, 1, 2]].
x = [10, 20, 30, 40].
route = discoverGather(bank, [0, 1, 2]).
positions = toList(route).
once = x[route].
same = once == x[bank[0]][bank[1]][bank[2]].
```

The output is `[40, 10, 10, 30]`. Both copies of 10 come from position zero. To find a source, follow a destination backwards through the selections. To check the route, send distinct position labels forwards and compare.

<!--visual:route-->

## Find a smaller controller

The [packaged controller](skills.html) emits two states and four operation numbers. Storing one byte per field for 64 cases takes 384 bytes. Packing two 2-bit states and four 3-bit choices takes 16 bits per case, or 128 bytes.

The search discovers that the first state and two choices depend only on that state’s previous value and the event. The other three fields depend on the second state and the event. Each group now needs 4 × 4 records of one byte each. **32 bytes** cover both. This calculation excludes identifiers, the bank, the archive and verification data.

## Choose a budget

<!--visual:budget-->

At eight visits per case, precomputing the routes adds 512 bytes. The forecast drops from 32,768 to 12,288 indexed reads. At one visit the setup cost outweighs the savings. The 24 actual events are unchanged in both runs.

Try [a budget of 31](playground.html#skill) to see the smallest candidate refused. The native CLI can still run the original package without a plan. The search compares a bounded family of representations and a specified cost. The [independent checker](#evidence-boundary) checks every one of the 64 records and 1,024 route coordinates. Neither check predicts how many milliseconds you save.
