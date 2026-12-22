# Seven complete programs

Pick a job, run it and change an input. Each file contains its data and its logic. All seven run on the CPU in this tab, including the one that trains a model.

<div class="program-index">
<a href="#restock-the-pantry"><span>01</span> Restock a café <small>Records</small></a>
<a href="#bill-two-bike-rides"><span>02</span> Bill two bike rides <small>Shapes</small></a>
<a href="#dispatch-a-technician"><span>03</span> Dispatch a technician <small>Queries</small></a>
<a href="#trace-a-recalled-library"><span>04</span> Trace a dependency <small>Paths</small></a>
<a href="#compare-suppliers"><span>05</span> Compare suppliers <small>Ranking</small></a>
<a href="#calibrate-a-thermometer"><span>06</span> Calibrate a thermometer <small>Training</small></a>
<a href="#confirm-an-order"><span>07</span> Confirm an order <small>Sessions</small></a>
</div>

Use **Run** to see `result`. **Playground** opens the same source with a guided edit. The down arrow saves the original file. For [local execution](install.html), use `ebo run --checked --select result invoice.ebo` with any of the first six filenames. The last program asks for two replies.

Want to separate a shared library from its caller? [Price a cart in three files](modules.html#price-a-cart-in-three-files) with a private shipping policy, a public function and a small prelude.

## Restock the pantry

The café has eight bags of coffee, but three are already promised to customers. A buyer wants twelve available for tomorrow. The order has to fit a $90 budget.

```ebo-file
programs/restock.ebo
```

**Order seven bags of coffee and four boxes of tea.** The total is $83.50. The zero beside oat milk tells the buyer it was checked. Reserve a fourth bag of coffee. That one extra bag takes the total to $93 and changes `withinBudget` to false.

The [item contract](structures.html) checks the fields on each row. The price calculation stays in whole cents.

## Bill two bike rides

Zoe took two rides at the same hourly rate for exactly the same time. The receipt includes a credit. A billing system that sums distinct prices could lose half the fare.

```ebo-file
programs/invoice.ebo
```

**Zoe owes $12.50.** The two trips are different graph resources, so each contributes 700 cents. Delete `; credit 150` from the rental and the bill comes to $14. The [optional field](paths.html) lets a complete record omit the credit. Two different credits would violate the contract.

## Dispatch a technician

A job needs both plumbing and wiring. It has to be the same technician, in the right district, with no booking that morning.

```ebo-file
programs/dispatch.ebo
```

**Lee can go.** Sam works in the wrong district, Jo has one skill and Tom is busy. Change Tom’s appointment to `afternoon` to get a second candidate. Open the playground and clear **Binding** to inspect the evidence for Lee.

The two skill matches share a technician key. `atLeast` compares the number of distinct skills with the job’s requirements. Subtracting the busy roster relies on the schedule being complete.

## Trace a recalled library

A team needs to rebuild every service that includes an old parser. Calendar has already dropped that dependency in the proposed fix. Is booking clear too?

```ebo-file
programs/outage.ebo
```

**Booking is still affected.** The count drops from four to two. Booking still includes the parser through HTTP. The graph records what each service depends on, so the query [reverses the edges](paths.html) to find clients and follows them through any number of layers. Try removing the HTTP edge instead.

## Compare suppliers

A team needs two units on Friday. One quote omits freight. Use an explicit estimate for that quote and keep track of which price depends on it.

```ebo-file
programs/supplier.ebo
```

**Elm wins by one.** Elm costs 51 and Pine costs 52. Oak’s lower price is irrelevant because it delivers on Monday. Change the freight estimate to 10 to see both leaders, then to 12 to see Pine win.

The costs are keyed by supplier and field. The predictor uses negative costs because the highest score wins. In the playground select `freightEvidence` to inspect the estimate, or `offers` for the scored cards. [Keyed features](keyed-features.html) explains when missing data can be filled.

## Calibrate a thermometer

Five pairs of readings tell us how a new thermometer differs from a reference probe. Train the correction, reload its parameters and correct two readings.

```ebo-file
programs/calibrate.ebo
```

**The corrected readings are about 21 °C and 24 °C.** The loss falls from 1.5 to less than 0.00001. Set the number of updates to one to see how much error remains.

The [chunked mean](higher.html#chunked-means-and-second-derivatives) processes two rows, two rows and one row. The last reading gets the same weight as every other reading. The [inference bundle](training.html) stores the fitted values and a contract. The local program supplies the formula. These five illustrative readings show the calculation only.

## Confirm an order

A customer requests twelve items. Only nine are available. Ask them to approve the revised quantity and total before returning an order.

```ebo-file
programs/confirm.ebo
```

**Reply with `12` and then `true`.** The quote is nine items for $24.75. Return to the confirmation checkpoint and reply `false`. The alternative history ends at zero. No purchase or external call occurs.

Run `ebo session start confirm.ebo result shop first.json` to capture the first request locally. The [session guide](sessions.html) covers replying, replaying and keeping a native process resident.

## Build something larger

For multiple files, start with a [project prelude](playground.html#scopes/main.ebo) or [declare a package](packages.html). [Atlas](https://github.com/lyxsus/ebo/tree/main/integration/atlas) combines a reviewer policy, training, model reload, evidence and interactive cards in a local application.

## Run a launch board

Open [the single-file board](playground.html#scopes/board.ebo). Ada owns a three-point review and two points of writing. Bo owns a five-point release. Set `completed` to `[]` for ten points or `["R1"]` for seven. Try `update([], (actor: "bo", id: "S1"))` to see why shipping requires review.

The [native board](https://github.com/lyxsus/ebo/tree/main/integration/board) splits assertions, code and tests into separate files. Start from the repository root with a fresh output path.

```sh
ebo fetch --offline --locked integration/board/main.ebo
ebo test integration/board
ebo doc integration/board/main.ebo --rdf
ebo release integration/board board.json
ebo invoke board.json workload '[["R1"]]'
```

`test DIR` discovers suites in `main.ebo` and immediate `tests/*.ebo` files. `release` runs those checks and writes the linked Ebo source bundle, its digest and an RDF interface graph. `invoke` checks the digest and regenerates the interface before executing. Keep the file private if it includes private source or RDF. The digest detects accidental changes. Verify the publisher independently.

### Replay a local change

```sh
ebo state integration/board/main.ebo journal '{"id":"review","base":0,"event":{"actor":"ada","id":"R1"}}'
ebo subscribe journal 0
```

Repeat the first command to replay its receipt. Change the request ID while keeping base zero to trigger a stale revision. The local host trusts the supplied actor string. Use this example with trusted callers only.
