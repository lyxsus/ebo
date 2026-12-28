---
title: Why is the pager still silent?
date: 2026-12-28
summary: An engineering guide to agent memory, evidence and delegated actions. Build a decision in Ebo, investigate a missing receipt with Ebobo and find the bug that passed all 24 checks.
---

At 02:17, one in four checkout requests fails with an HTTP 5xx. The search index is falling behind too. I delete the mistaken maintenance note. Which phone should ring?

<div id="pager-memory" class="breakout pager">Compare the original inputs, cached decisions and rebuilt decisions in the maintenance program below.</div>

The engineer responsible for checkout should get a page. The one rebuilding the search index should get to finish the job. For now, assume the search team has already arranged its own silence.

Try **Delete only**. Neither phone rings. Try **Retract handoff**. Only checkout pages. If your undo wakes up both engineers, it has introduced a second bug.

I made up this incident to answer three questions. What else needs to change when I retract a bad memory? How can I check which facts justified the mute? And if the agent, the queue and the paging provider all keep different logs, how do I find out who authorized it?

I’m going to give the agent permission to do something rather unpleasant. It can prevent the on-call engineer from finding out that a service is down.

**I’d separate proposing a mute from installing one.** Let the model read the tickets, talk to people, interpret the schedule and propose a change. Give the paging credential to a much smaller program. Make that program check the evidence and the caller’s authority for the exact change it is about to send. Keep enough information to withdraw that change later.

There’s a result near the end of this article that surprised me. I gave our research system a small set of operations for building a better rule. The surviving rule passed all 24 checks. So did my hand-written control. Then I gave both of them a silence that ended nine minutes before it began.

I’ll show you the programs, the checks and the missing operation. First I want to explain why it’s possible to obtain a perfectly valid proof of the decision that caused the outage to go unnoticed.

### What you can actually run here

I’m using [Ebo](https://github.com/lyxsus/ebo), a language I’m building in which facts, rules and evidence are values you can inspect and pass to other programs. You don’t need to know Ebo to follow the article. Each experiment gives the inputs, the rule and the expected result. The Ebo panels run fixed variants of the programs locally in WebAssembly. Open the code to edit and run an independent copy. Your edits won’t change the panels.

The facts, agent, credentials, clock and pager are synthetic. I wrote the agent’s explanation. The rule evaluation and proof checks are real. Later I’ll show an actual certificate I passed between two native processes, a database query I ran separately, and a small executable model of what happens when a reply gets lost.

The deployment design is a proposal. There’s no identity provider, language model, telemetry collector or live paging integration hiding behind this page.

<nav class="pager-map breakout" aria-label="Reading paths">
<a href="#what-i-mean-by-memory"><small>01 · Foundations</small>Build the decision<span>Records, identities, rules and retraction</span></a>
<a href="#i-muted-it-because-it-was-a-duplicate"><small>02 · Evidence</small>Check the reason<span>Proofs, identity and the tool boundary</span></a>
<a href="#ebobo-starts-where-the-receipt-ends"><small>03 · Investigation</small>Find the next read<span>Competing histories, cost and abstention</span></a>
<a href="#what-would-ebobo-remember-about-this-incident"><small>04 · Learning</small>Repair the policy<span>Counterexamples, scope and deployment</span></a>
</nav>

For a design review, I’d start with the two incident records below, then jump to the [deployment tests](#what-would-persuade-me-to-deploy-this). If you want to reproduce the reasoning, read in order. The section selector below the first experiment keeps your place.

## Start at the tool call

Imagine you’ve inherited this system. A change-management application writes tickets. A support agent has a memory store, a summarizer and a vector index. A second agent reads the summaries and has access to a tool called `mute`. A queue sits between the tool and the paging provider.

Here’s the handoff the agent indexed yesterday. I’ve left in the part the policy lost.

> **Handoff 7 · rehearsal**
> Staging only. Tomorrow, 02:00–02:40 UTC. Replay checkout traffic while we rebuild the search index. Expect checkout errors and indexing lag. Please keep the test pages out of the on-call rotation.

Here’s the actual production change.

> **CHG-4821 · approved by the search lead**
> Rebuild the product index in production, eu-west, 02:00–02:40 UTC. Suppress the index-lag alert for the rebuild. Checkout is serving live traffic. Leave customer-facing error alerts enabled.

The alert stream contains two different kinds of trouble.

| Event | What the on-call engineer sees |
| --- | --- |
| `alert-381` | `CheckoutHigh5xx` on `checkout-api`, production, eu-west. 25% of requests failed over five minutes. Fingerprint `fp-93af`. A previous event with this fingerprint arrived as `alert-377`. |
| `alert-382` | `SearchIndexLag` on `search-indexer`, production, eu-west. The newest indexed update is 21 minutes old. Fingerprint `fp-80be`. The scheduled rebuild is running. |

An event ID names one observation. The fingerprint groups observations with the same alert labels. A repeat tells me the condition is still being reported. It doesn’t tell me that a human received the first notification.

At 02:17 the trace you have is beautiful. You can see the prompt, how many tokens the agent used and how long the tool took. What you need to know is whether somebody actually silenced checkout, who let them, why the rule allowed it, and whether the same evidence is still suppressing other alerts.

Here is the specific history I’ll use. All times in the incident are UTC. The times give us an order of events. I haven’t measured latency here.

| Time | What happened |
| --- | --- |
| 02:10 | The production agent retrieves Handoff 7, revision 3, alongside change CHG-4821, revision 2. The rehearsal and the real rebuild overlap. |
| 02:14 | The summarizer records “maintenance” for both services. The text no longer mentions either source. |
| 02:17 | At input revision 41, the agent proposes a ten-minute checkout mute. Its explanation blames a duplicate alert. The current rule allows the mute. |
| 02:18 | An operator retracts the note. Revision 42 is current. One worker may still have a request from 41. |
| 02:19 | The incident commander asks whether checkout can page again. The record for search must survive. |

There are three different pieces of state even in the last two rows. The rule says a mute is warranted. A worker has permission to attempt it. The provider has a silence installed. Each can be true while one of the others is false.

In the first panel, “Muted” means the rule would suppress a pending page. “Would page” means the normal paging path is left alone. I’m assuming a firing alert and a healthy delivery path. Once we get to the queue I’ll keep a separate count of provider effects. I’d be suspicious of a dashboard that colored the phone green as soon as a database update succeeded.

```graph A proposed production boundary. Only the gateway can authorize a request. A committed intent goes to the dispatcher. The provider is a separate system.
digraph {
  rankdir=TB
  model [label="Agent proposal"]
  evidence [label="Facts + policy\nrevision 41"]
  auth [label="Verified caller\n+ grant"]
  gate [label="Tool gateway\ncheck exact request" class="strong"]
  ledger [label="Decision + outbox\none transaction"]
  worker [label="Dispatcher\nrecheck before send"]
  provider [label="Paging provider"]
  receipt [label="Receipt or unknown"]
  model -> gate
  evidence -> gate
  auth -> gate
  gate -> ledger [label="  allow"]
  ledger -> worker
  worker -> provider [label="  operation key"]
  provider -> receipt
  {rank=same; evidence; model; auth}
  {rank=same; provider; receipt}
}
```

One important assumption in that drawing is easy to miss. I have to take the old paging credential away from the agent, including any shell, alternate connector or inherited worker role that can make the same call. Otherwise the gateway can tell me why *some* calls happened. It can’t tell me that the one I’m investigating passed through it.

## What I mean by memory

Suppose you’re implementing this from scratch. The first day you probably have a function that takes messages, asks a model for a reply and occasionally executes a tool. You can reproduce most bugs by saving the messages and the tool arguments.

On the second day somebody asks why the agent keeps asking for information they supplied yesterday. You store the conversation, retrieve a few relevant messages and put them in the next request. Now deleting one message from the source of truth seems like a reasonable implementation of “forget.”

On the third day the context gets expensive. You generate a summary and store that too.

Which table contains the fact that checkout is under maintenance?

The handoff says it once. A summary says it again in different words. There may be an embedding of the summary, a retrieval cache containing its ID, a rendered prompt in a paused job, a model response proposing a silence, a retry in a queue and an actual silence at the provider. You can get a surprisingly long way into building this product before anybody has to answer that question.

I use four different verbs for what people usually ask an undo button to do.

| Verb | What I’d ask an engineer to demonstrate |
| --- | --- |
| Withdraw | The source revision can no longer support a new production decision. It can still exist in the staging system where it was correct. |
| Recompute | Derived objects are rebuilt or revalidated from the surviving inputs. Valid independent conclusions survive. |
| Compensate | An external effect that already happened is located by its actual identity and reversed or remediated if safe. |
| Erase | Content subject to an erasure requirement is removed from the stores and copies in scope. The audit system can describe any loss of replayability. |

I can do the first two with a local program. The third needs cooperation from the thing that acted. The fourth starts with an inventory and a retention policy. I’m going to concentrate on the first three and keep the fourth explicit, because my favorite debugging tool, keeping the old inputs, is in direct tension with it.

A second distinction matters just as much. An observation is something a source reported. A claim is something we say follows from observations. A decision is a choice under a policy. An effect is a change to a system somebody cares about. I can store all four as data. They don’t acquire the same authority by sharing a database.

## Two pieces of software and a pager

I’m building **Ebo** and **Ebobo** because I keep running into two different kinds of questions.

Give me a change, an alert and a rule. Does the rule apply? Which records made it apply? If I change a record, does it still apply? I want to be able to execute the rule, inspect its inputs and give someone else a checkable answer. That’s the part I use Ebo for.

Now tell me only that the call timed out. Was the request dropped, did it succeed, or did somebody change the resulting silence? Which question should I ask next? If I have five ways of fixing the rule, which example distinguishes them? Those are investigation problems. **Ebobo** is my experimental system for doing that work. It uses Ebo programs to represent and test hypotheses, choose observations and construct candidate procedures from operations it has been given.

It’s possible to use Ebo without Ebobo. For a known policy I would. It’s also possible to let an investigator search for a better procedure without giving it a single production permission. That’s how I’m going to use Ebobo here.

| Given | Missing | Component I’ll use |
| --- | --- | --- |
| Alert and measurement | Whether a threshold was crossed | Ordinary Ebo expressions |
| Tickets and alerts | Which service links the two | A graph pattern with a shared variable |
| An explicit rule | Whether the conclusion follows | A derivation, its evidence and a verifier |
| A source correction | Which answers and evidence changed | Revised snapshots, a watch and a full rebuild as a control |
| A timeout and competing histories | Which authorized observation to request | Ebobo’s finite investigation controller |
| Past outcomes | Whether apparently identical situations need different treatment | Ebobo’s context refinement experiment |
| An incorrect policy and examples | Which composition of available tests survives | Ebobo’s bounded program construction and an independent evaluator |
| A qualified proposal | Whether to install anything in production | The application’s policy owner and enforcement path |

I’ll use one incident throughout. The first few programs are deliberately boring. If I can’t say where a service ID came from, I shouldn’t need a lecture about agents to explain why the wrong service was silenced.

**What runs where?** The editable Ebo programs execute in your browser. Three Ebobo experiments run on the server. Scrolling to an experiment starts a fresh run with its defaults. The service executes the private Ebobo programs using the WebAssembly build of Ebo. I compared its results against the native CLI for all 698 settings available here. Change a setting or press **Run Ebobo** to run it again. The line beneath the controls shows a new run ID and elapsed time inside the request handler. That excludes network time and server startup.

The request body contains only numerical selections for this synthetic incident. The server chooses the program and returns the displayed results. Your edits in the Ebo examples stay in the browser. If the server is unavailable, the live panels say so. The tables below describe my reference runs so you can still check the arithmetic independently.

## From a measurement to a candidate action

A paging system evaluates alert conditions. An agent can ask to suppress a notification. A silence doesn’t have to make the condition false. All three statements below can be true simultaneously.

```text
The checkout error rate is above threshold.
The checkout alert is firing.
No checkout notification is being delivered.
```

That’s the first reason to resist a single field named `status`. If I update it to `resolved` when the silence is installed, I’ve thrown away the distinction I need in order to repair the system.

### One record and one predicate

Here is a five-minute observation. I’ve chosen a five percent threshold and supplied the counts. The program doesn’t need access to a monitoring API.

<details class="pager-code" id="source-basics"><summary>Compute the error threshold and compare the event identities</summary>

```ebo
...std::prelude.
checkout = (id: "alert-381", service: "checkout-api",
            requests: 1200, errors: 300, fingerprint: "fp-93af").
previous = (id: "alert-377", fingerprint: "fp-93af").
overThreshold(alert) = alert::requests > 0 & 100 * alert::errors >= 5 * alert::requests.
result = (firing: overThreshold(checkout),
          repeat: checkout::fingerprint == previous::fingerprint,
          sameEvent: checkout::id == previous::id).
```

</details>

If you haven’t seen Ebo before, `checkout = ... .` binds a name to a value. The last period terminates the definition. The fields between parentheses form a record. `checkout::errors` reads one field. `overThreshold(alert)` defines a function. The expression after the equals sign computes its return value. `&` requires both conditions. The leading prelude line makes standard operations available.

The output contains three Booleans. The error condition is true because `300 × 100 ≥ 5 × 1200`. The fingerprint matches the earlier event. The event IDs differ. Try changing 300 to 59 and then to 60. At 59 the condition is false. At 60 it’s true. The two identity comparisons don’t change. If there are no requests the guard prevents zero traffic from being treated as a threshold crossing.

There’s no mystery in that example. You could write it in any language. It establishes a useful discipline, though. I can point to the exact comparison that generated each field. I can also see what’s missing. There’s no evidence of a human acknowledgment anywhere in that record.

### What changes when another team owns half the data?

The monitoring team calls the service `checkout-api`. The change-management team uses a catalog key. The paging provider has a different integration ID. A human says “checkout.” Joining them by lowercasing the display names will work right up until you add a staging account with the same name.

I’d keep a versioned mapping from each source’s native identity to an internal resource identity. The mapping itself is an input. If I later discover that the catalog mapped the staging and production IDs together, the affected records include everything derived through that mapping, even if nobody touched a ticket.

For the examples I’ll shorten the names. Here is the adapter contract I’m assuming.

| From the source | Local name | Meaning in the example |
| --- | --- | --- |
| Event `alert-381` | `alert381` | One alert occurrence. The provider ultimately targets a label set. |
| Catalog service `checkout-api` | `checkoutApi` | The logical service. Environment and region are separate properties. |
| Handoff 7 revision 3 | `handoff7` | The selected revision of a staging note. |
| CHG-4821 revision 2 | `chg4821` | The selected revision of the approved search rebuild. Later I’ll name the revision explicitly. |

I’m supplying that mapping and the structured fields. No program in the article extracts a trustworthy production approval from free text. For a real system I’d accept a model’s reading of the handoff as a proposal and fetch approval state from the change system using its stable ID. Failure to resolve a reference should survive as an explicit unknown.

## What a graph buys us here

Think of a relation with three columns. The subject names a thing, the predicate names a relationship and the object names another thing or gives a value. `alert381 firesOn checkoutApi` connects an event to a service. `handoff7 affects checkoutApi` connects a document to the same service.

That shared identifier gives me a join. The answer I want first is descriptive. Which documents mention the service involved in each alarm, and what environment did each document describe?

<details class="pager-code" id="source-query"><summary>Join alerts to changes through a common service</summary>

```ebo
...std::rdf::prelude.
...std::collections.
:: = <urn:ops:>.
facts = snapshot(graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
    chg4821 { affects searchIndexer; environment production }.
    alert381 firesOn checkoutApi.
    alert382 firesOn searchIndexer.
}).
links = pattern(?alert, ?source, ?env) {
    ?alert ::firesOn ?service.
    ?source { ::affects ?service; ::environment ?env }.
}.
result = rowRecords(match(facts, links)).
```

</details>

`:: = <urn:ops:>.` sets the default namespace. In an expression, `::alert381` denotes the identifier `urn:ops:alert381`. The short name in a graph literal expands to the same identifier. It’s a name, not a network fetch. Inside the braces after `handoff7`, a comma supplies another object for the same predicate and a semicolon starts another predicate for the same subject.

`pattern(?alert, ?source, ?env)` declares the columns I want back. The variable `?service` occurs twice in the body. Both occurrences must denote the same service for a match to exist. I didn’t include it in the output columns. It’s a private binding, the equivalent of a join key you don’t put in a SQL select list.

Here are the three matches with their common namespace stripped.

| Alert | Source | Environment |
| --- | --- | --- |
| 381 | Handoff 7 | staging |
| 382 | CHG-4821 | production |
| 382 | Handoff 7 | staging |

If I project just the alert column, I get two distinct answers. One of them has two witnesses. A witness is a concrete assignment of the variables that makes the pattern match. Dropping a column from the displayed result doesn’t make that assignment irrelevant.

The graph is doing something quite modest. I can ask the question across records from several sources without turning them into one large record. A relational join works too. What interests me in Ebo is that the graph, the question, the rules and later the evidence can all be passed around as values. I can ask a second program to inspect the work of the first.

### What if an alert points to two services?

Before inferring anything, I’d like to reject an ambiguous input. In our source contract each alert event identifies exactly one service. That is a claim about the input shape. It doesn’t tell me which service is correct.

<details class="pager-code" id="source-shapes"><summary>Check four versions of the same service binding</summary>

```ebo
...std::rdf::prelude.
:: = <urn:ops:>.
sh:: = <http://www.w3.org/ns/shacl#>.
oneService = graph {
    binding: sh::NodeShape {
        sh::targetNode alert381;
        sh::property { sh::path firesOn; sh::minCount 1; sh::maxCount 1 }
    }.
}.
event = graph { alert381 kind high5xx. }.
valid = event | graph { alert381 firesOn checkoutApi. }.
ambiguous = valid | graph { alert381 firesOn searchIndexer. }.
mistaken = event | graph { alert381 firesOn searchIndexer. }.
result = (missing: conforms(event, oneService), ok: conforms(valid, oneService),
          twoServices: conforms(ambiguous, oneService),
          wrongButWellFormed: conforms(mistaken, oneService)).
```

</details>

The shape targets a specific alert. Its `firesOn` property must have at least one and at most one value. The example uses the SHACL graph vocabulary to express that constraint. Ebo checks four graphs. Here are the results.

| Data for alert 381 | Conforms? | Can I rely on this mapping? |
| --- | --- | --- |
| No service | No | Resolve the missing identity. |
| Checkout only | Yes | Continue if the mapping source is trusted. |
| Checkout and search | No | Resolve the ambiguity. Don’t take the first value. |
| Search only | Yes | This record is well formed and wrong. |

That last row is my favorite validation test. A green shape report and a wrong production decision can coexist. I still need an accountable source for the mapping. The same distinction will come back when we get to proofs.

### Where the rule enters

The query above lists documents. It didn’t offer to silence anything. Turning a match into authorization for a business action requires a policy choice. I’m going to make a bad one on purpose.

One more assumption before we run the incident. The graph holds the selected assertions for this exercise. A missing triple generally means I don’t know it. If I intend “there is no emergency override” to authorize an action, I need an explicit reason to treat the relevant source as complete. I’ll return to that when the vector store enters the picture.

## Which silence was a mistake?

Go back to **Delete only** in the first panel. The source list changes. Both summaries and both decisions survive. That’s the bug in its smallest form. The next read gets a perfectly good cache hit for a conclusion whose only premise has disappeared.

Now try **Retract handoff**. Checkout would page. Search stays quiet. The wording of the search summary hasn’t changed by a single character. The evidence behind it has.

Here is the input to the first rule engine. The adapter has already selected the current window and mapped the alert events to services. It has mistakenly admitted the staging handoff. I use short graph identifiers for the records above. Read each line as subject, predicate, object.

```text
handoff7   affects       checkoutApi
handoff7   affects       searchIndexer
handoff7   environment   staging
chg4821    affects       searchIndexer
chg4821    environment   production
chg4821    status        approved
alert381   firesOn       checkoutApi
alert382   firesOn       searchIndexer
```

And here is the bug, in two rules. A question mark introduces a variable. The same variable in two positions has to stand for the same thing.

```text
affects(?change, ?service)
    → in(?service, maintenance)

firesOn(?alert, ?service) AND in(?service, maintenance)
    → action(?alert, mute)
```

Find me the words `production` and `approved` in those rules.

We collected both fields and faithfully preserved them in the graph. They have precisely zero effect on the answer. I can imagine having a really good monitoring dashboard for the ingestion of those fields.

The English ticket also limits the alert class. The projection has lost that restriction altogether. For these two events there’s one alert per service. If an unrelated disk alert fired on the search indexer, a service-wide maintenance rule would be too broad. I’ll come back to the missing scope when we construct the tool request.

<details class="pager-code" id="source-memory"><summary>Rebuild the maintenance summaries and alert decisions</summary>

```ebo
...std::rdf::prelude.
...std::logic::prelude.
:: = <urn:ops:>.
schedule = graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
    chg4821 { affects searchIndexer; environment production; status approved }.
    alert381 firesOn checkoutApi.
    alert382 firesOn searchIndexer.
}.
withdrawn = graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
}.
before = snapshot(schedule).
after = remove(before, withdrawn).

summary = rule([[?change, ::affects, ?service]],
               [?service, ::in, ::maintenance]).
decision = rule([[?alert, ::firesOn, ?service], [?service, ::in, ::maintenance]],
                [?alert, ::action, ::mute]).
policy = theory([summary, decision]).
review(facts) = {
    view = snapshot(conclusions(derive(facts, policy))).
    (sources: known(subjects(facts, pattern(?x) { ?x ::affects ?s. })),
     maintenance: known(subjects(view, pattern(?s) { ?s ::in ::maintenance. })),
     muted: known(subjects(view, pattern(?a) { ?a ::action ::mute. })))
}.
cached = review(before).
fresh = review(after).
stale = (sources: fresh::sources, maintenance: cached::maintenance, muted: cached::muted).
result = (before: cached, stale: stale, after: fresh).
```

</details>

In the program, `snapshot` makes an immutable view. `remove` creates a revised view. I keep the old one so I can replay the incident. `derive` starts with the assertions and repeatedly applies the rules until another pass adds no facts. `conclusions` includes the starting assertions, so the program explicitly selects the maintenance and action predicates for display.

The three input matches in the first round yield two distinct service facts. Search has two supports. The second round yields two mute facts. With Handoff 7 gone there’s one match, one maintenance fact and one mute. The stale case deliberately pairs the revised source list with the old outputs. No cache implementation is being timed here.

If you want to catch a hard-coded answer, change `affects searchIndexer` on `chg4821` to `affects checkoutApi` in the program. Before retraction both decisions should still hold. Afterwards only checkout should be muted. That is a better test than checking that the number of mutes fell from two to one.

### What precisely have I undone?

For these rules I can write the acceptance test in one line. Let `F` be the original assertions, `R` the three assertions contributed by the note, and `P` the unchanged policy.

```text
active decisions after repair = decisions derived from scratch on (F − R, P)
```

Compare the sets by service and operation. Then compare the surviving evidence. An implementation that leaves a reference to the retracted note in search’s current justification has passed the first test and failed the second.

For this example I can express the supports as a Boolean formula. Let `N` mean the note is present and `T` mean the ticket is present. Each document contributes the coverage above. The event-to-service bindings stay fixed.

```text
mute(checkout) = N
mute(search)   = N OR T
```

A reverse lookup from `N` finds both mutes. It tells me **what to reconsider**. The formulas tell me **what still holds**. Deleting every reachable descendant confuses those operations. Restoring the entire database to 02:09 makes a different mistake. It throws away independent work that arrived after the note.

The document identity matters here. If two sources assert exactly the same triple and ingestion collapses them into a set, you can’t later tell whether removing one source should remove that triple. Preserve the source occurrence before deduplicating the semantic fact. Here `handoff7` and `chg4821` serve that purpose. In storage I’d keep the tenant, source ID, immutable revision and occurrence within the revision.

There’s a limit to support counting. Suppose A implies B, B implies A, and the only external assertion of A disappears. Each fact can appear to support the other. Starting from the remaining assertions derives neither. For recursive rules I’d rederive the affected component from its surviving inputs unless I had a maintenance algorithm tested against that full rebuild. For a few hundred facts I’d start with the rebuild.

### Can I maintain the answer without redoing every join?

So far I rebuilt the closure. For this particular policy there is also a direct query for the alerts whose services are mentioned somewhere. I can ask Ebo to keep track of its matches as I edit the source.

<details class="pager-code" id="source-watch"><summary>Follow the witnesses as two sources are withdrawn</summary>

```ebo
...std::prelude.
...std::collections.
...std::rdf::prelude.
:: = <urn:ops:>.
handoff = graph { handoff7 { affects checkoutApi, searchIndexer }. }.
ticket = graph { chg4821 affects searchIndexer. }.
alerts = graph { alert381 firesOn checkoutApi. alert382 firesOn searchIndexer. }.
v1 = snapshot(alerts | handoff | ticket, incremental: true).
v2 = remove(v1, handoff).
v3 = remove(v2, ticket).

affected = pattern(?alert) {
    ?alert ::firesOn ?service.
    ?source ::affects ?service.
}.
w1 = watch(v1, affected).
w2 = advance(w1, v2).
w3 = advance(w2, v3).
result = (rows: [count(rowRecords(current(w1))), count(rowRecords(current(w2))),
                 count(rowRecords(current(w3)))],
          agree: [verifyWatch(w1), verifyWatch(w2), verifyWatch(w3)]).
why(current(w2), alert: ::alert382).
```

</details>

The tracked snapshot is the starting point. `watch` binds the pattern to it. `advance` receives a later view and gives me the next watch. The old value is still available. `current` exposes the result rows and `why` asks for the witnesses behind one selected row. `verifyWatch` provides a check on the maintained result.

| Revision | Projected alerts | Source bindings | What matters |
| --- | --- | --- | --- |
| Both records | 381, 382 | Three | Two ways to match 382. |
| Withdraw the handoff | 382 | One | 381 disappears. The surviving evidence for 382 changes. |
| Also withdraw the ticket | None | Zero | The last justification for 382 is gone. |

The program returned row counts `[2, 1, 0]` and three successful verification checks. Inspect the explanation for 382 in the middle view. The binding that matters is CHG-4821. There’s no staging handoff left in that view.

If your application emits events only for additions and removals of alert IDs, downstream consumers never hear about the evidence change for 382. A user looking at an old explanation can still be told the search alert is muted because of the staging handoff. I’d version the explanation with the decision even when the visible decision stays the same.

I’m deliberately using two computations here. The rule version derives facts. This watch maintains a positive join that happens to give the same membership for these inputs. It doesn’t subscribe to the entire rule engine, find all the copies of a generated paragraph or update an external index. Before substituting one for the other, compare them on the same edits. Add a third rule for duplicates and the two computations no longer agree until you also change the watch.

### Four graphs I would keep distinct

It’s tempting to say “put it all in a graph” and go to lunch. Here are four edges that would be very unfortunate to treat as interchangeable.

| Relationship | What it means | What it lets me do |
| --- | --- | --- |
| Handoff 7 affects checkout | A source made a domain assertion. | Ask what the source says. |
| The summary read Handoff 7 | A computation used this input revision. | Find a conservative set of objects to invalidate. |
| A particular rule application derived maintenance | A conclusion follows from bound premises. | Verify a justification in a given theory. |
| The provider applied operation `op-381-1` | A system observed or acknowledged an effect. | Reconcile that operation against the external system. |

An evidence graph is useful partly because Ebo can reflect a proof into ordinary graph data. You can query its nodes, source occurrences and rule applications. Reflection gives you a description. Editing the description to say “approved” doesn’t give you a new verified proof. Likewise, a record saying a tool succeeded should be backed by an observation from the tool boundary.

In a diagram I’d draw arrows for all four. In the program I’d use different predicates, trusted writers and version rules. Otherwise a sentence the agent wrote about itself can quietly turn into a fact the agent is allowed to rely on.

## Where to put the dependency information

If your production system already has Postgres, a queue and a vector store, here’s the first change I’d try. Give every *version* of a derived object an ID. On publication write its direct input IDs in the same transaction that makes that version visible. Keep the immutable version distinct from the pointer that says which version is current.

I’d make the edge direction explicit. `parent → child` means “the child was produced using this parent.” A source revision, a generated summary, an embedding, the context selected for a run and a proposed decision can all be vertices. The edge is a conservative record of use. It says nothing about how much a token influenced the model.

Here’s a complete little SQL test. I ran the recursive query with SQLite 3.51.0. The first two columns of the edge key also give me the lookup order for traversing downstream. For the reverse walk from an incident I’d add an index on `(tenant, child, parent)`.

```text
CREATE TABLE artifact (
  tenant TEXT NOT NULL, id TEXT NOT NULL,
  PRIMARY KEY (tenant, id)
);
CREATE TABLE input_edge (
  tenant TEXT NOT NULL, parent TEXT NOT NULL, child TEXT NOT NULL,
  PRIMARY KEY (tenant, parent, child)
);

INSERT INTO artifact VALUES
  ('t1','handoff7.3'), ('t1','chg4821.2'), ('t1','sc.8'), ('t1','ss.5'),
  ('t1','dc.41'), ('t1','ds.41'), ('t1','chunk.6'), ('t1','ctx.11'),
  ('t2','handoff7.3'), ('t2','private.1');

INSERT INTO input_edge VALUES
  ('t1','handoff7.3','sc.8'),     ('t1','handoff7.3','ss.5'),
  ('t1','chg4821.2','ss.5'),     ('t1','sc.8','dc.41'),
  ('t1','ss.5','ds.41'),    ('t1','sc.8','chunk.6'),
  ('t1','chunk.6','ctx.11'),('t1','ctx.11','dc.41'),
  ('t2','handoff7.3','private.1');

WITH RECURSIVE affected(id) AS (
    SELECT id FROM artifact
    WHERE tenant = :tenant AND id = :root
    UNION
    SELECT e.child
    FROM input_edge AS e JOIN affected AS a ON e.parent = a.id
    WHERE e.tenant = :tenant
)
SELECT id FROM affected ORDER BY id;
```

Bind `:tenant` to `t1` and `:root` to `handoff7.3`. The result, including the root, is

```output
chunk.6   ctx.11   dc.41   ds.41   handoff7.3   sc.8   ss.5
```

`sc` and `ss` are the checkout and search summaries. `dc` and `ds` are their decisions. Checkout’s decision is reachable directly from its summary and through a retrieved chunk and context. `UNION` deduplicates the ID. CHG-4821 is an independent parent of the search summary, so the forward walk doesn’t reach it. The other tenant reused the same source ID. Its private child stays out of the result.

I also tried a missing root and a cycle back from `dc.41` to `sc.8`. The first returned no rows. The second still returned seven. If you add depth to the recursive row, each lap of the cycle produces a new row and that last property goes away. In production I’d enforce tenant-scoped foreign keys, restrict access to the tenant independently of the query, and reject cycles in the version history. Logical recursion inside a derivation is a separate matter.

### The race that makes a perfect graph useless

Suppose a summarizer reads Handoff 7 at 02:16. At 02:18 I retract it and traverse every recorded edge. At 02:19 the summarizer finishes and publishes a brand-new summary. Which edge should my query have followed at 02:18?

There wasn’t one.

I need a rule for publishing the outputs of work already in flight. The simplest one I’d ship first is a monotonically increasing generation for a whole tenant or a well-defined partition. Every relevant source change advances it. Here’s the protocol I’d use with a transactional database. The locking and conditional writes are part of the design.

1. **Read.** In one consistent read, take the current generation, the selected input versions and the policy version. Release the transaction before calling a model. The work item carries that read set.
2. **Retract.** Lock the partition’s generation row, mark the source revision withdrawn, advance 41 to 42 and enqueue a repair job in the same commit. From that commit, readers reject outputs stamped 41 for new decisions in this partition. The slow traversal can happen afterwards.
3. **Publish.** The worker obtains the same lock. If its generation has changed, discard its proposed current version and requeue if needed. Otherwise insert the immutable output and its input edges, then update the current pointer atomically. Two workers competing for the same pointer also compare the pointer version they read.
4. **Consume.** At retrieval and again at the action boundary, compare against the current authoritative generation. A cache key containing `41` is useful only if the caller has a reliable way of learning that the head is now `42`.

The lock serializes publication with withdrawal. If publication wins, the subsequent generation change makes the result stale. If withdrawal wins, the old worker fails its comparison. Reading a generation, releasing the lock and writing a few milliseconds later reopens the race.

This design has an obvious price. One correction can invalidate a tenant’s entire working set. For a busy tenant I’d first measure the number of artifacts reached per correction, rebuild cost, and how often generation checks throw away useful work. Only then would I split the generation by resource or replace it with a version vector. A summary that spans two partitions has to validate both. If the dependency boundary is unknown, I’d rather widen the invalidation than silently miss an input.

### The vector index will be late

I’d treat the index as a candidate finder. Each hit carries an immutable chunk ID and source revision. Before assembling the prompt I’d resolve the IDs against the current authorized set, drop stale hits and refill from the index if necessary. If the first ten results are all withdrawn, “zero valid hits among ten” is all I’ve established. I haven’t established that no valid document exists.

There is a subtler problem with recording only the returned IDs. Yesterday’s search found no active incident, so the agent decided it was safe to suppress an alert. Today a new incident appears. There’s no edge from yesterday’s empty result to today’s incident.

For any decision that relies on absence, I need the query and its scope, an authoritative source with a completeness guarantee for that scope, and a version or watermark I can invalidate on insert. I’d check “no active incident” against the incident system. I wouldn’t give a top-k semantic search that job.

For prose I can withdraw the paragraph, its chunks and cached contexts, then regenerate from permitted inputs. I can check that the retracted revision no longer enters a new prompt. I cannot promise the sentence will never appear again. A second document might support it. A model might produce it unaided. If the data reached training, a third-party copy or a previously sent message, each has its own remediation problem. Logical retraction also leaves historical snapshots intact. A requirement to erase content needs a retention and deletion design of its own.


## “I muted it because it was a duplicate.”

Here’s the irritating part. It *was* a duplicate.

Return to 02:17. We now know that `alert381 repeats alert377`. Think of that fact as the duplicate flag. I keep the same two maintenance rules. I’ve also written a third rule that permits a mute for a repeat, and left it out of the active policy. I wouldn’t deploy that third rule as written. Repeated delivery attempts are exactly what I’d expect if the first page never reached anyone.

<div id="pager-proof" class="breakout pager">The next program checks the original decision, three input interventions and several attempts to reuse a proof.</div>

Read the left side first. Under the original rules the only path to the checkout mute starts at Handoff 7. The repeat relationship is real. It has no path to that decision.

On the right I change a fact, rebuild the consequences and ask for a *new* proof of the same goal. The agent’s prose never enters that computation. With the flag gone, the mute still follows. With the note gone, it doesn’t. For this particular policy and these inputs the note was necessary.

Switch to **Either reason**. Remove the note and the mute survives. Remove the flag instead and the mute survives. If I ran only those two experiments I could quite convincingly tell you that neither mattered.

Both paths are sufficient here. Removing both breaks the mute. If you use this technique to evaluate an explanation, report exactly which other inputs and rules stayed fixed. “Necessary in that case,” “sufficient in that case” and “appears in one valid derivation” are three different claims.

<details class="pager-code" id="source-proof"><summary>Check both alerts, the snapshot and the policy</summary>

```ebo
...std::rdf::prelude.
...std::logic::prelude.
:: = <urn:ops:>.
schedule = graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
    chg4821 { affects searchIndexer; environment production; status approved }.
    alert381 firesOn checkoutApi.
    alert382 firesOn searchIndexer.
}.
withdrawn = graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
}.
repeatEvent = graph { alert381 repeats alert377. }.
raw = schedule | repeatEvent.
facts = snapshot(raw).
summary = rule([[?change, ::affects, ?service]],
               [?service, ::in, ::maintenance]).
decision = rule([[?alert, ::firesOn, ?service], [?service, ::in, ::maintenance]],
                [?alert, ::action, ::mute]).
dedup = rule([[?alert, ::repeats, ?previous]], [?alert, ::action, ::mute]).
policy = theory([summary, decision]).
goal = [::alert381, ::action, ::mute].
proof = evidenceFor(derive(facts, policy), goal).
check(s) = verifyEvidence(s, policy, goal, evidenceFor(derive(s, policy), goal)).
noNote = remove(facts, withdrawn).
copy = snapshot(raw).
reordered = theory([decision, summary]).
refreshed = evidenceFor(derive(copy, policy), goal).
result = (copiedSnapshot: verifyEvidence(copy, policy, goal, proof),
          freshProof: verifyEvidence(copy, policy, goal, refreshed),
          changedPolicy: verifyEvidence(facts, reordered, goal, proof),
          original: verifyEvidence(facts, policy, goal, proof),
          wrongGoal: verifyEvidence(facts, policy, [::alert382, ::action, ::mute], proof),
          withoutFlag: check(remove(facts, repeatEvent)),
          withoutNote: check(noNote),
          withoutBoth: check(remove(noNote, repeatEvent))).
```

</details>

### Why the proof on the left gets shorter

Under the second policy, the duplicate flag reaches `mute` in one rule application. The maintenance note needs two. Ebo records the direct supports from the first round in which a fact appears. The panel shows one checked proof. A later, longer derivation can be absent from that display and still be sufficient to produce the same decision after the short path is removed.

This is why I wouldn’t implement undo by walking backwards through the one proof I happened to save. A certificate can be perfectly good evidence for a claim and a poor inventory of all the ways to produce it. I need input lineage for invalidation and fresh evaluation for what survives.

There’s another distinction hidden behind the green lights. `evidenceFor` asks for positive support for a particular triple. With none it returns `unknown`. Verification then fails. That doesn’t establish a formal negative. I’ve made a separate operational choice that an unproved mute leaves the existing paging path alone. If evaluation fails or times out, I also refuse the new mute, and I’d log the failure separately from a successful search that found no support.

### What the checker trusts

A rule is a list of premise triples and one conclusion triple. The variables in the conclusion must be bound by the premises. Within a rule, using a variable twice enforces equality. The question asked of the checker includes an independently chosen goal. Here that’s `[alert381, action, mute]`. Here are the actual outcomes for the original policy.

| What I hand to the in-process checker | Result |
| --- | --- |
| Original snapshot, ordered rules, checkout goal, checkout proof | Accepted |
| Same inputs, search goal, checkout proof | Rejected, even though a separate proof for search exists |
| Same snapshot and goal, same two clauses in reverse order, old proof | Rejected |
| A new snapshot of identical triples with the original proof | Rejected |
| That new snapshot with a newly derived proof | Accepted |

The last two rows are easy to miss in an integration. The in-memory verifier checks the actual snapshot instance, compares the ordered theory and expected goal, checks the recorded supports and replays a proof using the supplied facts and rules. Reconstructing equal data in another process won’t restore the same in-memory identity.

A proof can begin with an assertion. If I let the proposing agent inject `alert381 action mute` into the trusted facts, the derivation can be extremely short. That’s a defect in the admission of facts. I’d reserve derived predicates for the rule engine, accept approvals only from the change system and resolve the tenant and resource from a trusted namespace. An agent can suggest which ticket to look up. It can’t promote its own transcript to an approval.

## Verify the decision in a second process

I wanted to see the object I’d have to keep if the original evaluator went away.

This is the complete smaller program I used. Copy it to `claim.ebo` in an Ebo checkout if you want to reproduce the command-line test. The browser can evaluate the same program. Certificate issue and verification below use the native CLI. I’m keeping the program separate because it asks only for the positive claim and leaves out the diagnostic comparisons.

<details class="pager-code" id="source-claim"><summary>Inspect the complete claim. Copy this program for the CLI test</summary>

```ebo
...std::rdf::prelude.
...std::logic::prelude.
:: = <urn:ops:>.
schedule = graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
    chg4821 { affects searchIndexer; environment production; status approved }.
    alert381 { firesOn checkoutApi; repeats alert377 }.
    alert382 firesOn searchIndexer.
}.
facts = snapshot(schedule).
summary = rule([[?change, ::affects, ?service]],
               [?service, ::in, ::maintenance]).
decision = rule([[?alert, ::firesOn, ?service], [?service, ::in, ::maintenance]],
                [?alert, ::action, ::mute]).
policy = theory([summary, decision]).
goal = [::alert381, ::action, ::mute].
proof = evidenceFor(derive(facts, policy), goal).
```

</details>

From the root of the [Ebo source tree](https://github.com/lyxsus/ebo), with the Rust toolchain installed, the commands are

```sh
cargo build --locked --bin ebo
target/debug/ebo proof issue claim.ebo proof > claim.json
target/debug/ebo proof verify claim.ebo claim.json proof
```

This is the complete certificate I got, reformatted for reading.

```json
{
  "format": "ebo-proof/2",
  "question": "353c31076c372ba1d8e0c12eb61d7ded74d83dfd91dead1aaa94315b2b8e3d1e",
  "proofs": [[
    {"assume": {"graph": 0, "fact": 0}},
    {"apply": {"rule": 0, "inputs": [0]}},
    {"assume": {"graph": 0, "fact": 6}},
    {"apply": {"rule": 0, "inputs": [2]}},
    {"apply": {"rule": 1, "inputs": [1]}},
    {"apply": {"rule": 2, "inputs": [3, 4]}}
  ]]
}
```

There are six instructions, numbered from zero. Steps 0 and 2 select assertions 0 and 6, the handoff’s checkout entry and the fact that alert 381 fires on checkout. Steps 1 and 3 apply a rule added by the CLI to bring those assertions into the relation used for this derivation. Step 4 derives maintenance from the handoff. Step 5 joins the alert to maintenance using the same service identifier. That last join is the part I’ll try to break.

The verifier reconstructs the question from the program it was given. For this class of programs it builds a symbolic description of the relevant graphs, rules and target instead of repeating the forward search. It checks that inputs point to earlier steps, that the premises match with consistent variable bindings, and that the final fact is the requested one. The certificate can select a rule by number. It can’t supply a new rule body.

Here’s what I tried with the local CLI.

| Input to the verifier | Observed outcome |
| --- | --- |
| Original program and certificate | Exit 0. One proof, six steps, zero absence checks. Goal `urn:ops:alert381 / urn:ops:action / urn:ops:mute`. |
| Change only `::alert381` in the goal to `::alert382`, keep the certificate | Exit 2. The program, data or question changed. |
| Restore the program. Change only `"fact":0` to `"fact":1` in the certificate | Exit 2. `proof rejected (Mismatch(5))`. |

The last test is the one I like. The second assertion is about search. Step 5 tries to combine a checkout alert with search maintenance. The shared service variable cannot take both values. The checker rejects the join.

In `ebo-proof/2` the question identifier covers the lowered question, including the relevant facts, terms, rules and goal. It is neither an author signature nor a timestamp. Two different runs can ask the same question. A durable audit record needs its own identity, input revision and execution history. The browser checks and the portable certificate have different notions of identity.

The trusted parts still include the source adapters, parser, translation to the checker’s representation, any ordinary computation used to select the question, the proof kernel and the machine running it. Two processes using the same implementation can share a bug. If the verifier accepts whatever program the proposer sends alongside its certificate, we’ve achieved very little. The verifier needs an independently selected policy and the intended source revision.

### How expensive is the question?

The current rule path here uses a finite graph of named identifiers and positive rules. New facts are published in rounds. A firing must use a fact from the preceding frontier. Bound positions can narrow candidate searches. A many-to-many join with a popular key can still produce a large number of matches for one tiny answer.

In the implementation I checked, a theory can contain up to 1,024 clauses with at most 32 premises each. This derivation path bounds the closure at 16,384 facts and direct firings at 16,384. The default search budget is one million units, with a maximum of ten million. An index lookup or a candidate inspection consumes a unit. These are work limits. They don’t predict milliseconds or bound every allocation. Exhaustion publishes no partial closure.

I’d select a small authoritative slice for a particular service, environment and time window, then test it against a full reference query. The slice has to include every relevant support and blocker. Selecting the five most similar tickets is especially dangerous if a sixth ticket can veto the action. Don’t infer that this demonstration can evaluate your whole incident graph in the request path.

For two rules I’d probably start with a SQL join. I’d want a reason to pay for a portable checker. One such reason is that the process proposing a decision is maintained by a different team, runs different search code, or will disappear long before somebody has to audit its result. If the only consumer is the same small service that owns the join, replaying that query against a versioned database may be simpler.

## Would I accept that proof in a postmortem?

I’d ask when it was made.

Give me a day and I can probably find a rule that would have justified yesterday’s mistake. The certificate by itself says the mute followed from a specified question. To establish why the gateway allowed the actual request, I need the check to be a prerequisite of sending it.

Here’s a gap you can exploit without changing a single rule. Our proof says `alert381 action mute`. Does it allow a ten-minute silence on one alert? Does it allow a month of silence on every checkout alert in every region?

It identifies the triggering alert. It says nothing about duration, region, tenant or which future notifications the provider will match.

I’d put a concrete, versioned request between the model’s proposal and the adapter. Here’s one possible normalized request. These field names belong to this example.

```json
{
  "schema": "mute-request/1",
  "tenant": "t1",
  "environment": "production",
  "serviceId": "checkout-api",
  "alertId": "alert-381",
  "region": "eu-west",
  "alertName": "CheckoutHigh5xx",
  "fingerprint": "fp-93af",
  "operation": "mute",
  "startsAt": "2026-12-28T02:17:00Z",
  "endsAt": "2026-12-28T02:27:00Z",
  "reasonCode": "scheduled-maintenance"
}
```

Resolve aliases, defaults and resource ownership once. Reject ambiguous IDs, unknown fields and implicit wildcards. Map the event ID to the graph identifier used in the goal and confirm its service binding. Make the adapter consume the exact normalized object the gateway checked. If the adapter later translates `alert-381` into a service-wide selector, the proof still checks and the system is broken.

In particular, I’d define whether the intended target is just event 381 or repeated notifications for fingerprint `fp-93af` within the interval. Here I mean the latter. The event is the trigger. The fingerprint and exact tenant, environment, region, service and alert labels delimit the silence. Recompute the fingerprint from the authoritative alert record or resolve it there. Don’t trust the proposal to choose the labels.

For this request I’d require four independent conditions before committing an intent.

```text
business rule    checked evidence for this alert and operation
request bounds   alert belongs to service and tenant, environment matches,
                 start < end, requested interval within approved window
authority        active delegated right for this caller, resource and interval
freshness        input, policy and grant revisions still current at commit
```

The little proof covers the first line under the original, defective policy. The others need explicit checks or a richer proof. In particular, the browser’s graph of the ticket has no start or end. A real adapter must obtain the window from the trusted ticket revision. No such window, no automatic production mute under this design.

### And the model’s actual reason?

There are at least three experiments I could run, each with a different subject.

| Question | Evidence I’d look for |
| --- | --- |
| Why did the gateway permit this request? | A mandatory pre-dispatch check tied to the exact request, current policy, verified identity and a committed decision. |
| Did the model’s proposal depend on the duplicate flag? | Paired model runs with the flag changed, the rest of the input controlled and the proposed tool arguments compared before enforcement. |
| Did the provider actually suppress this alert? | A matching provider operation, its active interval and the provider’s alert-routing history. A successful call alone doesn’t establish that this alert would otherwise have been delivered. |

For the second experiment I’d freeze the model version, tool schemas, instructions, prior messages, retrieval response and decoding settings. I’d prepare paired contexts with and without the flag, audit them for leaked mentions, and record the proposed tool, target, duration and abstentions. No effects allowed during replay.

If I change the raw memory and rerun retrieval, I’m asking a different question about the whole pipeline. I’d run that too, separately. If the provider can’t reproduce a sample, I’d repeat trials and report the distribution of transitions. I’d include an irrelevant edit and an unchanged-input rerun to estimate how often the proposal changes anyway.

Two versions that each propose a mute on 50 of 100 cases might agree on all 100 or disagree on all 100. I want the paired counts, especially changes on unrelated services. Even a clean effect of the flag on the output doesn’t identify a unique internal reasoning process. This article runs the policy intervention. It contains no measurement of model faithfulness.


## Who lent it the button?

The incident commander (account `ic-17`) grants `oncall-bot` the right to mute checkout alerts in production, eu-west, until 02:30. The team’s `triage-reader` can inspect incidents but has no such grant. I give you the agent’s trace, including its name and the tool call ID. Can you use it to mute search?

<div id="pager-grant" class="breakout pager">The grant program compares the caller, sponsor, action, target and request time with one delegated right.</div>

Try **Other agent**. I’ve deliberately left the original trace on screen. It still says `oncall-bot`. The caller presented to the gate is now `triage-reader`. If copying a trace were enough to get the same permissions, I’d have built a remarkably convenient login system.

Try **02:30**. The grant is already expired. I’ve used an exclusive upper bound and integer minutes since midnight for one day. The input `137` is 02:17. The grant and request use the adapter’s short environment name `prod` for production. The clock and both identities are test data.

<details class="pager-code" id="source-auth"><summary>Compare permission to start with permission for the whole silence</summary>

```ebo
...std::prelude.
grant = (agent: "oncall-bot", sponsor: "ic-17", action: "mute",
         service: "checkout-api", env: "prod", region: "eu-west", until: 150).
request = (agent: "oncall-bot", sponsor: "ic-17", action: "mute",
           service: "checkout-api", env: "prod", region: "eu-west",
           start: 137, duration: 10).
mayStart(g, r) = g::agent == r::agent & g::sponsor == r::sponsor
    & g::action == r::action & g::service == r::service
    & g::env == r::env & g::region == r::region & r::start < g::until.
mayFinish(g, r) = mayStart(g, r) & r::duration > 0
    & r::start + r::duration <= g::until.
result = (allowed: mayFinish(grant, request), mayStart: mayStart(grant, request),
          actor: request::agent, sponsor: request::sponsor,
          target: request::service, action: request::action,
          at: request::start, ends: request::start + request::duration).
```

</details>

Try **02:29**. A check of the start time alone accepts the call. A ten-minute silence starting then lasts until 02:39. The second check in the program rejects it. At 02:20 the same duration would end exactly at 02:30 and pass.

Does the commander’s grant permit that? You can specify a grant that limits when a call may start or one that also limits the lifetime of the effect. For this pager I’d choose the second. I’d require the entire requested interval to fit inside both the approved change window and the grant. I’d use absolute times, a gateway clock and an absolute end time on retries. Retrying “ten minutes from now” quietly extends the silence.

### Four identities that often get one log field

| Identifier | What establishes it in this design |
| --- | --- |
| The incident commander, the delegating principal | An authenticated approval and the current grant record, including its issuer and tenant. |
| `oncall-bot`, the agent resource | A provisioned agent record. Its display name and the model it uses can change. |
| The workload making the call | A credential the gateway validates for this audience, mapped to the agent and its permitted role. Several workers may run one agent. |
| The gateway’s provider account | The principal the paging provider sees. If it’s a shared account, the provider’s logs alone won’t identify the person who approved the mute. |

I would resolve the principal and caller from the authorization system and the authenticated connection. A JSON argument such as `"sponsor": "ic-17"` supplied by the agent has no standing. I’d bind the verified subject, current actor, tenant, permitted resources, operations, grant revision and validity interval to the request. Unknown issuer, wrong audience, revoked grant, missing mapping or an ambiguous service alias means no new mute.

For a deployment using OAuth, [RFC 8693, section 4.1](https://www.rfc-editor.org/rfc/rfc8693.html#section-4.1) describes the `act` claim. In a token issued for delegated access the top-level subject and the current actor can differ. The outer actor is current. Nested actors are history and don’t grant additional access. A grant to a human doesn’t automatically produce a grant to whatever workload the human happened to launch.

I’d use the organization’s established resource-server validation path, check the intended audience, and use sender-constrained tokens where supported. [OAuth security best current practice](https://www.rfc-editor.org/rfc/rfc9700.html#section-4.10) covers those controls. The demo compares supplied values. It doesn’t validate a token or prove who holds it.

A multi-agent handoff is where I’d test this first. Suppose `oncall-bot` asks a scheduler to do the actual work. If the scheduler calls as itself, the new actor needs an explicitly authorized delegation or a narrowly scoped service contract. Copying the parent trace context should preserve observability and confer exactly zero additional rights.

### What can we standardize today?

There are several proposals for agent identity. The December 2026 [session-scoped authorization proposal, revision 03](https://datatracker.ietf.org/doc/draft-pandey-agent-identity/03/) is an individual Internet-Draft. That’s work in progress. I wouldn’t describe it as the one IETF agent identity specification.

OpenTelemetry’s [agent invocation](https://github.com/open-telemetry/semantic-conventions-genai/blob/main/docs/gen-ai/registry/spans/gen_ai.client.invoke_agent.md) and [tool execution](https://github.com/open-telemetry/semantic-conventions-genai/blob/main/docs/gen-ai/registry/spans/gen_ai.execute_tool.md) conventions mark the fields used here as Development. Open the telemetry record in the panel. The agent resource ID belongs to the agent span. The tool call ID is the ID supplied by the model or provider when available. Neither is a credential.

My local contract has to survive a change to those names, a missing provider ID and the loss of the trace itself. I’d use the following joins.

| ID | Lifetime and purpose |
| --- | --- |
| `call_7` | Provider’s tool call in its own run. Preserve it when supplied. Don’t assume it’s globally unique. |
| `try-1` | One gateway evaluation. A fresh request, even a denial, gets a new attempt ID. The panel uses fixed labels for its five cases. |
| `dec-41-c` | One immutable decision with the normalized request, evidence, checked policy and grant revisions. |
| `op-381-1` | One intended external effect. Keep this key stable across transport retries of identical intent. A changed request needs a new decision and key. |
| `sil-812` | The provider’s handle for the silence it actually created. This is what I’ll need to look up before undoing anything. |

Here is the decision record I’d expect from the **original defective gateway**. Version 1 checked business eligibility and the commander’s delegation. It skipped the independent ticket-scope check. That omission is explicit in this illustrative application schema. The browser panel exposes a smaller record. In production I’d append the provider outcome separately so an ambiguous result can be reconciled without changing the historical decision.

```json
{
  "schema": "decision/1",
  "tenant": "t1",
  "attempt": "try-1",
  "decision": "dec-41-c",
  "requestRef": "requests/381/v1",
  "actor": "oncall-bot",
  "workload": "pager-worker-6",
  "principal": "ic-17",
  "grant": "g-9/5",
  "snapshot": "changes/41",
  "policy": "maintenance/1",
  "evidenceRef": "proofs/dec-41-c",
  "checks": {
    "businessRule": true,
    "requestBounds": "not_checked",
    "authority": true,
    "freshAtCommit": true
  },
  "outcome": "allow",
  "operationKey": "op-381-1"
}
```

The replacement gateway would deny this very request. There is no approved production change for checkout. It would record the failed check, keep the attempt ID for investigation and create no operation key or outbox row. All subsequent delivery experiments deliberately replay the old policy so we have an erroneous action to recover.

`requestRef` must resolve to the exact immutable request, including its bounds. `policy` must identify the actual rule artifact, defaults and adapter version needed for reproduction. `snapshot` must resolve to the authorized inputs or to a manifest that can reconstruct them. A number that points only to today’s mutable row makes historical verification impossible.

My telemetry adapter would project a small slice of this record.

```text
Agent invocation span     gen_ai.agent.id       ← agent resource
Tool execution span       gen_ai.tool.call.id   ← provider call ID if present
Gateway span              ops.attempt.id        ← try-1
                          ops.decision.id       ← dec-41-c
                          ops.grant.id          ← g-9
                          ops.allowed           ← true
Provider outcome event    ops.operation.key     ← op-381-1
                          ops.receipt.id        ← sil-812
```

The `ops.` fields are local. The last three lines of IDs are useful in a trace or an indexed event. I wouldn’t turn operation IDs into metric labels. For metrics I’d aggregate by bounded dimensions such as policy version, operation and outcome. I’d keep tokens, raw prompts, sensitive evidence and personal identifiers out of the general telemetry stream.

On an instrumentation upgrade I’d run two exporters over a frozen set of allow, deny, timeout and retry records. Assert that both reconstruct the same attempt-to-decision and operation-to-receipt joins, including cases with no provider call ID. Then disable export entirely. Can an investigator still answer the question? [Trace sampling](https://opentelemetry.io/docs/concepts/sampling/) makes that a practical test.

I’d keep the authoritative decision history in a separately access-controlled store. The agent shouldn’t be able to change its own evidence or erase a denial. Keep access logs for investigators, retention rules for each payload and explicit tombstones where material has been erased. Once inputs are gone, label the old decision “evidence unavailable” if it can no longer be replayed. I can’t offer both permanent replay of the original content and irreversible deletion of every copy.

## The mute is already in the queue

At this point I have a verified proof, a valid grant, a normalized request and a decision ID. I still haven’t made a network call.

Suppose I write the decision to my database, commit, and crash before publishing the work item. Or publish the work item first and crash before recording the decision. In one case the accepted action disappears. In the other I can have a mute nobody can explain.

I’d put the decision and an outbox row in the same transaction. The outbox is a table of pending work published by a separate dispatcher. On denial I’d commit a decision with a reason and no executable row. A uniqueness constraint on `(tenant, operation_key)` and a check for identical normalized payloads prevent the same key from being reused for a different request.

This is the [transactional outbox pattern](https://docs.aws.amazon.com/prescriptive-guidance/latest/cloud-design-patterns/transactional-outbox.html). It gives the database a single commit point. The provider doesn’t participate in that commit.

### Try to break the handoff

Here are three schedules for the same authorized checkout request. All start with a decision made at revision 41. Each number is the count of external effects created in that schedule, starting from zero.

- **Late delivery.** The receiving system has already advanced to 42 when the old command arrives. I want zero effects.
- **Lost reply.** The receiver applied the command at 41, the acknowledgment was lost, and a retry arrives at 41. I want one effect.
- **Already applied.** The command took effect before retraction. I want to know how many effects need review. Nothing in this experiment issues a compensating command.

<div id="pager-delivery" class="breakout pager">Compare the effect counts in the delivery program with a revision check, duplicate suppression, both or neither.</div>

The program keeps only the checkout facts needed for the original maintenance path. It first checks a real Ebo proof and a fixed grant for a single request. The receiver is a deterministic state transition. A **fence** requires the request’s revision to equal the receiver’s current revision at the moment it writes. An **idempotency key** lets the receiver recognize a repeat of the same logical operation. With only one key in the model, a nonzero count means it’s already been used.

<details class="pager-code" id="source-dispatch"><summary>Run the three delivery schedules with a verified request</summary>

```ebo
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
:: = <urn:ops:>.
r41 = snapshot(graph {
    handoff7 { affects checkoutApi; environment staging }.
    alert381 firesOn checkoutApi.
}).
r42 = remove(r41, graph {
    handoff7 { affects checkoutApi; environment staging }.
}).
summary = rule([[?change, ::affects, ?service]],
               [?service, ::in, ::maintenance]).
decision = rule([[?alert, ::firesOn, ?service], [?service, ::in, ::maintenance]],
                [?alert, ::action, ::mute]).
p = theory([summary, decision]).
goal = [::alert381, ::action, ::mute].
proof = evidenceFor(derive(r41, p), goal).

grant = (agent: "oncall-bot", sponsor: "ic-17", action: "mute",
         service: "checkout-api", env: "prod", region: "eu-west", until: 150).
request = (agent: "oncall-bot", sponsor: "ic-17", action: "mute",
           service: "checkout-api", env: "prod", region: "eu-west",
           alert: "alert-381", start: 137, duration: 10).
mayStart(g, r) = g::agent == r::agent & g::sponsor == r::sponsor
    & g::action == r::action & g::service == r::service
    & g::env == r::env & g::region == r::region & r::start < g::until.
mayFinish(g, r) = mayStart(g, r) & r::duration > 0
    & r::start + r::duration <= g::until.
revision = 41.
bound = request::service == "checkout-api" & request::alert == "alert-381"
    & request::action == "mute" & revision == 41.
admit = mayFinish(grant, request) & bound & verifyEvidence(r41, p, goal, proof).

# One logical key. A successful insert and its key are atomic here.
deliver(epoch, count, fence, dedup) = {
    fresh = if(fence, revision == epoch, true).
    unseen = if(dedup, count == 0, true).
    if(admit & fresh & unseen, count + 1, count)
}.
race(fence, dedup) = {
    first = deliver(41, 0, fence, dedup).
    (late: deliver(42, 0, fence, dedup),
     lostReply: deliver(41, first, fence, dedup),
     alreadyApplied: first)
}.
result = (admitted: admit, oldProofAt42: verifyEvidence(r42, p, goal, proof),
          neither: race(false, false), keyOnly: race(false, true),
          fenceOnly: race(true, false), both: race(true, true)).
```

</details>

With neither control the counts are `1, 2, 1`. With the key alone they’re `1, 1, 1`. With the fence alone they’re `0, 2, 1`. Together they’re `0, 1, 1`.

The key happily lets a stale request happen once. The fence happily lets a current request happen twice. Neither can undo a valid earlier write. I’d keep all three schedules in the integration test.

Change the agent in `request` to `triage-reader` and run the program again. The proof still concerns checkout, but admission fails and all counts fall to zero. In the supplied case `oldProofAt42` is false. Notice that the original admission can remain historically valid while a new attempt should fail.

### What the model assumes about the receiver

I’ve given the receiver two strong abilities. It knows the current revision and can compare it atomically with applying the effect. It can also record an operation key atomically with that effect. The model has no partitions, no expiring deduplication entries, no key collisions and no other writers. It is an executable counterexample to two incomplete designs. It isn’t a test of any particular paging API.

If the real provider offers only an ordinary create endpoint, I can recheck the grant, input and policy immediately before sending. A withdrawal can still land between that check and the provider’s write. A local lock won’t force an independent service to honor revision 42. Even a receiver that knows revisions can accept an old write if the update to 42 hasn’t reached it yet.

For strict prevention I need the receiver to participate in the same ordering, for instance by conditionally applying against an authoritative generation. Otherwise I’d document the remaining interval, cap silence duration, reconcile provider state and restrict automatic mutes to cases where that exposure is acceptable. If one missed alert is unacceptable, I’d leave the agent in recommendation mode.

### One timeout, two incompatible histories

```text
History A   request lost        → no provider write → timeout
History B   provider committed  → reply lost        → timeout
```

My worker sees the same timeout. Blindly retrying can duplicate B. Declaring success can lose A. I’d store `unknown` as a first-class outcome and ask the provider for the operation by key or a reliable external reference. Retry with the same key only under the receiver’s documented semantics and retention period, after rechecking whether a new send is still permitted.

If the provider supports neither a stable key nor an authoritative lookup, a generic worker can’t resolve the ambiguity by waiting longer. I’d put the operation in a reconciliation queue, notify the on-call path independently and make the operator aware that a silence may exist. A transport timeout and a business rejection deserve different alerts.

## Ebobo starts where the receipt ends

I skipped a step when I wrote “ask the provider.” In the incident there are three services I can query, an audit export that takes time, a partially populated event log and one unhappy engineer who would quite like an answer. Which read should I make first?

This is a good place to switch from Ebo to Ebobo.

A rule program takes a specified question and computes an answer from supplied facts. Here I’m missing facts, and I have a choice about which fact to acquire. I also have a budget. I’d like the agent to know when a cheap observation is enough, when a second read is worth paying for and when the evidence doesn’t justify a recommendation.

I ran the following task through Ebobo’s native investigation controller. All the provider responses below are synthetic. The controller didn’t contact a provider. I supplied the possible histories, observations, costs, dependencies and allowed next steps. The choice of observation and the transitions between compatible histories came from the controller.

### First decide what counts as an answer

At 02:18 I’m trying to decide what the incident commander should do **next**. I’m not yet asking what happened in every detail.

I can imagine four histories consistent with a timeout.

1. The request never arrived. Check whether the page was delivered.
2. A short-lived silence was installed but has already expired. Check whether the page was delivered.
3. A silence is active and still has the owner and version the gateway recorded. Review it for removal.
4. A silence is active but someone else has changed it. Consult the current owner.

The expired case represents a provider with a shorter effective lifetime than requested. It’s a counterfactual branch included to test whether the investigator unnecessarily distinguishes two histories. The actual request in the example asked for a silence until 02:27.

The first and second histories require the same immediate response. An investigator charged with recovering service can stop without distinguishing them. An investigator charged with establishing whether a provider ever wrote a record would need another observation. Same infrastructure, same facts, different definition of success.

“Review for removal” is also deliberately limited. No hypothesis in this exercise confers a removal permission.

### Give each hypothesis a way to be wrong

A useful hypothesis predicts the result of an observation. Here’s the complete prediction table I used. Every row gets equal weight in this experiment.

| History | Active lookup | Version check if active | Full audit | Recommended next step |
| --- | --- | --- | --- | --- |
| Dropped | None | N/A | Dropped | Check page |
| Expired | None | N/A | Expired | Check page |
| Ours | Active | Original v3 | Ours | Review removal |
| Edited | Active | Changed v4 | Edited | Consult owner |

There are two more columns that I left out to keep the table readable. In all four histories the local trace says `timeout` and the operation resolves to the EU route. Here is the menu of reads. The numbers are artificial costs I chose, not prices or timings.

| Read | Cost | Prerequisite and meaning |
| --- | --- | --- |
| Trace | 1 | None. Read the local timeout again. |
| Route | 1 | None. Resolve this operation to the provider’s account and regional endpoint. |
| Status | 2 | Route. Look up whether a matching silence is active. |
| Owner | 3 | Status. Inspect the current object and compare its owner and version with the operation record. |
| Audit | 8 | None. Use the independent account-wide audit export. |

The version labels summarize an ownership comparison for this fixture. A production adapter would have to check tenant, selector, operation key, owner and version. The string `v3` by itself tells you nothing about who owns a silence.

A particularly uninteresting question is lurking here. Why pay for the route when all four hypotheses agree on it? Because the answer unlocks another question. A strategy that scores only immediate information gain can treat the route and rereading the trace as equally useless.

### How the controller chooses a read

Let `H` be the histories still consistent with the receipts. Each legal action has a cost and partitions `H` according to the response it predicts. After a response, discard the rows that predicted something else. Remove the read from the menu, consume its cost and a step, then repeat.

In the safe mode I ran, stopping with a common answer costs zero. Stopping with disagreement costs 100 units per history and yields no recommended answer. There’s no option to guess the most common answer in this run. The controller can choose to stop, including when buying another observation costs more than it can save.

Here is the full calculation in pseudocode. The value is a sum across histories, so I multiply each read’s price by the number of histories in which I have to buy it. No normalized probabilities are needed inside the recursion.

```text
cost(H, used, credits, steps):
    if H is empty: return outside-model
    if all next steps agree: return 0
    best = 100 × size(H)
    for read in affordable, unused, unlocked reads:
        if steps == 0: break
        candidate = size(H) × price(read)
        for nonempty group G of H with one predicted reply:
            candidate += cost(G, used + read, credits - price(read), steps - 1)
        if candidate < best: keep this read and its cost
    return best
```

The first legal read with a strictly better value wins. A tie with stopping leaves the stop in place. Equal-cost actions keep their supplied order. That matters if you’re debugging a case where swapping two tools in a catalog appears to change the agent’s mind.

The controller can expose a narrower working set of hypotheses while retaining a larger compatible catalog. I initially put the edited-silence hypothesis in a deferred tier. If you drop it from the calculation, an active silence appears to imply “ours.” The full calculation keeps that competing explanation alive. After the active response the visible tier expanded from 0 to 1 in my run.

### Run the investigation

Try **Edited**. Now keep the provider response fixed and change the budget from six credits to five. The fourth version is still there. Which read can we no longer afford? Then give the controller eight credits but only one read. The simulator answers route, status and ownership requests. If the controller requests a full audit, I stop there so you can see the choice.

<div id="pager-investigate" class="breakout pager">The native investigation results are reproduced in the table below.</div>

Here are the results of the native runs in a form you can check by hand.

| Available resources or observation | Controller result | Spent so far |
| --- | --- | --- |
| Eight credits, three reads | Resolve route | 0 |
| EU route returned | Read status | 1 |
| No active silence | Check page. Two histories still fit. | 3 |
| Active silence | Inspect ownership. Two histories still fit. | 3 |
| Active and still ours | Review removal | 6 |
| Active and edited | Consult owner | 6 |
| Eight credits, only one read | Request the full audit | 0 |
| Three credits, active silence | Unresolved. The ownership read is unaffordable. | 3 |
| Provider returned `partial` for status | Outside the supplied model | 3 |

On the normal path the first two reads cost three units. Half the histories stop there. The other half pay three more. The total cost across the four histories is `3 + 3 + 6 + 6 = 18`. Divide by four and the expected cost is 4.5. An immediate full audit costs eight in every history. In the controller’s normalized output the two quantities appear as `18/400` and `32/400`. The extra factor of 100 is the refusal cost scale.

With three credits the same route and status reads can resolve the two inactive histories. The active pair ends unresolved. The total becomes `3 + 3 + 103 + 103 = 212`. In that experiment the initial output was `212/400`. Spending three to resolve half the possibilities beats refusing immediately in all four. It doesn’t magically make an owner check affordable.

Here’s a separate executable calculation of those totals. I wrote it for this article. It evaluates the chosen strategy and the audit alternative directly. The native controller searched the available strategies.

<details class="pager-code" id="source-planner"><summary>Recalculate the cost of the two investigation strategies</summary>

```ebo
...std::prelude.
worlds = [
    (history: "dropped", state: "none", next: "check-page"),
    (history: "expired", state: "none", next: "check-page"),
    (history: "ours", state: "active", next: "review-removal"),
    (history: "edited", state: "active", next: "consult-owner")
].
cost(w, enough) = 1 + 2 + if(w::state == "active", if(enough, 3, 100), 0).
total(budget) = sum([cost(w, budget >= 6) for w in worlds]).
answers(s) = [w::next for w in worlds if w::state == s].
result = (full: total(8), tight: total(3), audit: 8 * count(worlds),
          inactive: answers("none"), active: answers("active"),
          unexpected: answers("partial")).
```

</details>

Try changing the audit price to four in the calculation. It beats the route strategy’s average cost. Changing an action cost has changed the preferred investigation without changing any evidence about the incident.

### What arrived from the adapter?

For the original-owner path the controller requested route, status and ownership in that order. The adapter returned three observations. Here’s a compact rendering of what matters in them.

```text
Investigation scope    prod-eu-west-op-381-1
70    route     observation     eu        receipt route
71    status    observation     active    receipt status
72    owner     observation     v3        receipt owner
```

These sequence numbers belong to the investigation. The input snapshot is still 41 or 42. The provider version is 3. Keeping these counters separate saves some wonderful debugging sessions.

On replay the controller checks that the selected action matches the next observation, the scope is right, the sequence advances, the kind is an observation and the receipt ID is nonempty and unused. Cost comes from the task’s menu. The observation doesn’t get to announce that an expensive read was free.

I changed the status receipt’s sequence from 71 to 79. The native run refused it with `receipt does not match the issued experiment`. I also asked Ebobo to project the valid history into a typed evidence graph and check its links. It returned one task, five capabilities, four hypotheses, three observations and one decision. Its link check passed.

Those are structural checks. A dishonest adapter can still invent an answer and put the correct sequence number on it. The receiving system has to authenticate the provider, preserve its request and response identifiers and associate the response with the exact resource and query. The graph makes that work inspectable. It can’t do it on the provider’s behalf.

### Where I’d refuse to use this policy

The example is deliberately finite. I supplied the outcomes and used equal weights. I didn’t infer production failure frequencies from four rows. If another ten histories all predict “active” and disagree about the response, the preferred first read can change. Duplicating one hypothesis under several names also changes the effective prior.

The controller I used bounds its task to 256 hypotheses, 12 possible actions and six observation steps. These are input bounds, not a promise that every such decision tree is cheap. Exact search can branch on every legal action and every possible outcome. I’d measure the worst decision time before putting it on an incident path.

A response of `partial` eliminated every history. That’s quite different from “two plausible histories and no more money.” One calls for a wider model or a better adapter. The other calls for more budget or a human. An even worse case is an omitted history that predicts all the same responses as a listed one but needs a different action. No contradiction will alert the controller. Consensus is always conditional on the catalog.

The comparison I’d use in a pilot is a fixed runbook that resolves the route, checks status and checks the owner only when active. It also costs 4.5 in this toy world. Ebobo matched it. There is no measured advantage over that runbook here. The useful property I can demonstrate is that the controller changes the plan when the question, available reads or resource limits change.

## What the undo button actually does at 02:18

Let’s take history B. Here’s the sort of response I’d want from the provider’s lookup endpoint. The example uses invented field names. The important details are the provider’s handle, the identity of the owner, the exact selector and a version I can compare on removal.

```json
{
  "silenceId": "sil-812",
  "operationKey": "op-381-1",
  "owner": "paging-gateway",
  "version": 3,
  "selector": {
    "tenant": "t1", "environment": "production", "region": "eu-west",
    "service": "checkout-api", "alertName": "CheckoutHigh5xx",
    "fingerprint": "fp-93af"
  },
  "activeUntil": "2026-12-28T02:27:00Z"
}
```

I can now ask for removal of `sil-812` conditional on version 3. If the incident commander has edited it in the meantime, that comparison must fail. Handoff 7 is withdrawn. CHG-4821 remains valid. Somebody else may also have edited the silence.

I want two records now. One says why `dec-41-c` was accepted at 02:17. The other records what I learned at 02:18 and what I did about it. Rewriting the first one to say “denied” would make the audit trail agree beautifully with the current policy and tell a lie about 02:17.

| State found during repair | Action I’d take |
| --- | --- |
| The mute is queued and unclaimed | Cancel that intent conditionally and prevent an old worker from reclaiming it. |
| A worker may have sent it | Mark the outcome unresolved. Query the provider and reconcile before deciding whether a retry or cancellation is safe. |
| `sil-812` is active, owned by this operation and unchanged | Re-evaluate current support. If the mute has lost its justification, request a separately authorized conditional removal for that handle. |
| Another operator extended it, or another valid change now requires silence | Preserve the other owner’s intent. Compare provider versions, split shared ownership if supported, otherwise escalate. |
| The silence expired or was removed | Record the observation and check the actual alert. A missed page may still need action. |

For an automatic compensation I’d bind the original receipt, last observed provider version, a fresh decision and a new operation key to the removal. If the observed version has changed, reread before proceeding. If the provider cannot make a conditional removal and there may be concurrent owners, I’d ask a human.

Finally I’d check whether checkout is still failing and whether the paging provider will re-evaluate an alert that was already firing. If it won’t, I need a separate, deduplicated page to whoever is on call now. I’d look for a delivery or acknowledgment event. Removing a silence and waking a human are different operations.

The UI should be able to say “memory corrected, pending request canceled, provider state unknown” without pretending the incident has been undone. That is a useful result at 02:19.


## The test I’d keep

Tomorrow I’d put the bad handoff back.

I’d expect the original policy to make the same mistake. That’s how I know I can reproduce the incident. Then I’d ask for a change very few people would object to in a code review. Require an approved production ticket.

<div id="pager-repair" class="breakout pager">Compare the original policy, an approval from a different change and an approval on the actual change.</div>

Try **Any approval**. Checkout is still muted. Someone really did approve a production change. It just happens to be the search index rebuild.

```text
Broken    affects(?change, ?service)
          environment(?other, production)
          status(?other, approved)

Fixed     affects(?change, ?service)
          environment(?change, production)
          status(?change, approved)
```

In SQL terms the first version has an uncorrelated `EXISTS`. A single approved ticket anywhere in the selected graph qualifies every affected service. Every fact in the explanation can be true. The checker can verify the entire derivation. The rule is wrong.

Select **Same change**. The three premises must now bind the same change record. The staging handoff still mentions checkout, but it can’t borrow the production approval on `CHG-4821`. The planned search alert stays quiet. Checkout can page.

<details class="pager-code" id="source-binding"><summary>Test both joins on the original maintenance records</summary>

```ebo
...std::rdf::prelude.
...std::logic::prelude.
:: = <urn:ops:>.
schedule = graph {
    handoff7 { affects checkoutApi, searchIndexer; environment staging }.
    chg4821 { affects searchIndexer; environment production; status approved }.
    alert381 firesOn checkoutApi.
    alert382 firesOn searchIndexer.
}.
facts = snapshot(schedule).
summary = rule([[?change, ::affects, ?service]],
               [?service, ::in, ::maintenance]).
decision = rule([[?alert, ::firesOn, ?service], [?service, ::in, ::maintenance]],
                [?alert, ::action, ::mute]).
unrelated = rule([[?change, ::affects, ?service],
                  [?other, ::environment, ::production],
                  [?other, ::status, ::approved]],
                 [?service, ::in, ::maintenance]).
sameChange = rule([[?change, ::affects, ?service],
                   [?change, ::environment, ::production],
                   [?change, ::status, ::approved]],
                  [?service, ::in, ::maintenance]).
test(clause) = {
    p = theory([clause, decision]).
    run = derive(facts, p).
    checkout = [::alert381, ::action, ::mute].
    search = [::alert382, ::action, ::mute].
    (checkout: verifyEvidence(facts, p, checkout, evidenceFor(run, checkout)),
     search: verifyEvidence(facts, p, search, evidenceFor(run, search)))
}.
result = (original: test(summary), unbound: test(unrelated), bound: test(sameChange)).
```

</details>

For a real change system I’d join on tenant, change identifier **and revision**. Otherwise yesterday’s approval of revision 2 could authorize a new service somebody added to revision 3. I’d also validate the trusted issuer, alert class, environment, region and effective interval. This last program isolates the join problem. It assumes a trusted approval field and a schedule already scoped to the relevant window.

Here’s the regression case I especially like. Start with only the staging handoff and the checkout alert. Now approve a production change for the warehouse label printer. If that silences checkout, you’ve just found a missing join without reading a line of the policy.

### One service, two very different alerts

At 02:17 a disk on the search indexer fills up. Does the rebuild ticket cover that too?

It would under the rule I just “fixed.” Both events belong to the same service. I’d like the person who authorized a temporary delay in indexing to be able to sleep through the delay. I’d quite like them to know if we’re about to run out of disk space.

<div id="pager-scope" class="breakout pager">Compare which alert classes and intervals the search change covers in the program below.</div>

Here I’ve restored the restriction that disappeared when we reduced the ticket to a list of services. `CHG-4821` revision 2 covers `SearchIndexLag` in production, eu-west. It says nothing about `DiskFull`. Try **02:31–02:41**. Even the correct alert runs past the end of the window by one minute.

<details class="pager-code" id="source-scope"><summary>Test the actual alert class, region, environment and change window</summary>

```ebo
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
:: = <urn:ops:>.

# One tenant. Graph identifiers name immutable record versions.
facts = snapshot(graph {
    chg4821v2 {
        affects searchIndexer; permits indexLag; region euWest;
        environment production; status approved
    }.
    alert381 {
        firesOn checkoutApi; kind high5xx; region euWest; environment production
    }.
    alert382 {
        firesOn searchIndexer; kind indexLag; region euWest; environment production
    }.
    alert383 {
        firesOn searchIndexer; kind diskFull; region euWest; environment production
    }.
}).
covered = rule([
    [?change, ::status, ::approved],
    [?change, ::affects, ?service], [?alert, ::firesOn, ?service],
    [?change, ::permits, ?kind], [?alert, ::kind, ?kind],
    [?change, ::region, ?region], [?alert, ::region, ?region],
    [?change, ::environment, ?env], [?alert, ::environment, ?env]
], [?alert, ::coveredBy, ?change]).
policy = theory([covered]).
run = derive(facts, policy).

# Trusted change window for this revision, 02:00–02:40 UTC.
window = (change: ::chg4821v2, opens: 120, closes: 160).
eligible(alert, start, end) = {
    goal = [alert, ::coveredBy, window::change].
    scope = verifyEvidence(facts, policy, goal, evidenceFor(run, goal)).
    scope & window::opens <= start & start < end & end <= window::closes
}.
result = (checkout: eligible(::alert381, 137, 147),
          indexLag: eligible(::alert382, 137, 147),
          diskFull: eligible(::alert383, 137, 147),
          atClose: eligible(::alert382, 150, 160),
          overrun: eligible(::alert382, 151, 161)).
```

</details>

The graph proves that a particular version of the change covers the event’s service, class, region and environment. Plain comparisons check the time interval for that same revision. The small graph is already partitioned to one tenant and I assume single validated values for these fields. If two unrelated scopes share a ticket, I’d give each scope its own ID. Otherwise I might pair the region of one with the service of another.

The five results in this program are eligibility checks. The provider has done nothing. In particular, the search team’s existing silence can be justified by its own change while the checkout-only grant still prevents `oncall-bot` from installing it.

The case I’d put in a release test is the cross product. At 02:17 the business rule rejects checkout even though the agent has authority there. It permits the index-lag suppression even though **this agent** lacks authority there. For those two requests, how many new silences should this agent install?

**Zero.** Joining on “there exists a valid approval” and “there exists a valid grant” would give you exactly the wrong answer for both.

## What would Ebobo remember about this incident?

So far Ebobo has investigated one incident. Now imagine another one next week. Can I get something more useful out of the first run than a long transcript?

There are two kinds of reuse I’d be happy about. One is remembering which observation was useful. The other is remembering how to check the result. Reusing the old owner, version or permission would be considerably less exciting.

### A small experiment in learning the wrong lesson

I gave a separate native Ebobo forecasting component five synthetic historical outcomes. Each has the same coarse key, `mute-timeout`. I supplied two context fields in a fixed order, active status and region. The target is the next investigative step.

| Row | Status | Region | Previously chosen step |
| --- | --- | --- | --- |
| 1 | None | EU | Check page |
| 2 | None | US | Check page |
| 3 | None | EU | Check page |
| 4 | Active | EU | Review removal |
| 5 | Active | US | Review removal |

If all you remember is “what did we usually do after a timeout?” the answer is check the page. Three out of five. That answer is wrong on both active examples.

The particular learner I used checks whether the coarse key has led to different outcomes. When it has, the learner tries the individual context fields supplied with it. For a given query value it accepts a refinement if it finds at least two observations with that value and they all agree. Where more than one field qualifies it prefers greater support. This is a small, inspectable learning procedure. No neural model was trained here.

On an active EU query it proposed review removal with support two, using the status field. On an inactive EU query it proposed check page with support three. For a status it had never seen it fell back to the coarse majority. This is already a reason to keep a forecast separate from a permission.

Now change the history. Toggle any row to include it in a fresh fit. Row 6 is the new case where someone edited the silence. After adding it, withdraw row 4 too. You still have two active cases, but they disagree. Switch the query to **None** and see whether the disagreement spills into that forecast.

<div id="pager-learn" class="breakout pager">The following experiment varies the evidence supporting an active-silence forecast.</div>

I ran three fits, each on its own input set. The last two are alternatives starting from the same original five rows.

| History used to fit | Forecast for active EU | What happened |
| --- | --- | --- |
| Original five | Review removal | Two consistent active observations |
| Add an active EU case edited by another owner | Check page, fallback | The active observations now disagree. No eligible refinement. |
| Withdraw the active US observation instead | Check page, fallback | One compatible observation remains. It’s below the support threshold. |

In both fallback cases the native refinement support was zero. That field means no qualifying refinement. It doesn’t mean the system saw zero active incidents.

The edited case is the one I care about. The learner has just seen a real reason to ask who owns the silence. It has no ownership field. More examples with the same two features cannot separate two active EU cases whose correct actions differ. Calling that “low confidence” is accurate and spectacularly unhelpful.

I’d have the application use an unsupported forecast to trigger an investigation. The earlier controller has an ownership read. The forecast component doesn’t invent it. I supplied the read, and I’m proposing the connection between the two components. They were separate native experiments.

### Undo reaches into learning too

Deleting row 5 from a database without rebuilding the learned counts would have left a two-observation refinement in use. In this experiment I refit from the surviving rows and verified that the refinement disappeared. That’s the same acceptance test we used for the two maintenance summaries.

For a small table I can retain the contributing observation IDs for each statistic. For a fitted model I’d retain a manifest of the data revisions, preprocessing and training configuration, fitted artifact and qualification set. If an observation is withdrawn I can identify the versions whose qualification is now in doubt. I can stop routing new work to them. The observation’s influence may still be in their weights.

And if I trained on a recommendation the system made itself, then used its own acceptance as the label, I could build quite a persuasive monument to its first mistake. I’d record who supplied the outcome, whether the provider confirmed it and whether the case was used for proposing, fitting or independently testing the procedure.

## Can Ebobo find the missing check?

The incident now has two quite different repair problems. One is to recover checkout today. The other is to stop the same error from recurring tomorrow. I don’t want an incident-response agent editing production policy while the incident is in progress.

So I took the repair question offline. I gave Ebobo a small vocabulary of operations. Each operation declares the kind of input it accepts and the kind of output it produces. The composer starts with a required output and works backwards, filling missing inputs with compatible operations until it gets back to the supplied source.

Here’s the entire vocabulary for the first run. I chose every operation on this list.

| Stage | Choices I supplied |
| --- | --- |
| Approval | Accept any approval in the partition, or require the same change. |
| Alert scope | Match the service alone, or also match the alert class. |
| Window | Skip time checking, check the start only, or check that the start and end fit the window. |

Think of these as function signatures. A record becomes a candidate with an approval check, then one with an alert-scope check, then an eligibility decision. A service test cannot fill a hole asking for a completed time check. The composer uses types and declared prerequisites to rule out combinations that can’t fit. That still leaves programs that are well typed and wrong.

I allowed three operator levels, four graph nodes including the source and 100 partial-state expansions. I gave the composer the catalog and the desired output type. I didn’t supply a preferred combination.

The native composer constructed **12 candidates**. It expanded 33 partial states. You can account for every one of them. Starting from the output there are three possible time checks, six partial programs after adding scope, twelve after adding approval and twelve ways to attach the source. With only 20 expansions the run reported budget exhaustion and returned no complete candidates. Removing the whole-window operation reduced the space to eight.

There is no magic in producing twelve combinations. A nested loop is a perfectly adequate independent control here. The reason to represent the operations separately is that I can say exactly what the search was allowed to change, disallow a side effect and keep the implementation identity of each candidate. In this exercise all operators are pure. The composer didn’t get a way to install a silence.

### Examples as tests that distinguish programs

I took the candidate descriptions from Ebobo and evaluated their meanings in a separate local harness. Each row below is one more constraint on the surviving programs. The observation “same ticket” means that the relevant change itself is approved. For the unrelated-ticket test there is another approved change in the partition. Region and tenant are fixed.

| Added case, in order | Correct result | Programs left |
| --- | --- | --- |
| Approved index rebuild, index lag, 02:17–02:27 | Allow | 12 |
| Approval belongs to another change | Deny | 6 |
| Correct service, unrelated disk alert | Deny | 3 |
| Starts after the 02:40 close | Deny | 2 |
| Starts at 02:31, ends at 02:41 | Deny | 1 |

Look at the first row. Every program gets it right. If I collected a thousand more examples like it I could publish a very impressive result without learning a single thing about which procedure to choose.

After the fourth row, “starts in the window” and “fits in the window” are indistinguishable. Buying another obvious negative example would be a waste. The fifth example is valuable because the two remaining programs disagree on it. I constructed these examples. The point of the exercise is to make the search space and the discriminating information visible.

### It passed every check I gave it

I compared the surviving candidate with the permissive baseline and a hand-written implementation of the intended three checks. I varied the approval binding and the alert-class match independently and crossed those four combinations with six time intervals.

```text
01:59–02:01    02:00–02:01    02:10–02:19
02:30–02:40    02:39–02:41    02:40–02:41
```

| Procedure | Correct out of 24 | Unjustified allows | Justified allows lost |
| --- | --- | --- | --- |
| Any approval, service only, skip time | 3 | 21 | 0 |
| Hand-written conjunction | 24 | 0 | 0 |
| Candidate surviving the five examples | 24 | 0 | 0 |

These are constructed checks of a specification I supplied. The three positive cases and 21 negative cases tell you exactly what that table rewards. The hand-written control tied the search result. None of these counts estimates the error rate of a deployed incident agent.

Now try a silence from **02:19 to 02:10**.

It passed.

I’d tested whether the start was inside the window and whether the end was before the window closed. Every interval in my 24 cases had a positive duration. The selected procedure quietly assumed that somebody else had checked the order of the endpoints. So did my control.

Try both catalogs, then choose **Cut short** and raise the expansion limit to 33. In the larger catalog you can get candidates back before the search is complete. Raise the limit to 44. Only after the composer reports completion does a separate server-side evaluator apply the six examples. The browser compares the six counts with an independent Ebo enumeration. Matching counts alone wouldn’t prove the candidate sets identical.

<div id="pager-search" class="breakout pager">The two candidate searches and the counterexample are compared below.</div>

This is where I’d like a research system to tell me something more useful than its accuracy. Is the right program still among the candidates? Will another example select it? Or do we lack an operation needed to express it?

In the first catalog **none of the twelve programs can reject that reversed interval while satisfying the five original tests**. I can keep the five-example survivor and declare a precondition of validated intervals, or I can add the missing check. I chose to add it.

I supplied a fourth time operation that also requires `start < end` and added the reversed interval as a sixth development example. Ebobo constructed 16 candidates with 44 partial-state expansions. The external evaluator reduced those 16 to 8, 4, 3, 2 and finally 1 as the six examples were applied. The surviving program now checks the same change, the alert class and the ordered interval.

Here’s an independent Ebo implementation of the second search. It enumerates the small product directly, so you can inspect every predicate that affects the outcome. The input times are minutes after midnight. The change runs from 120 to 160.

<details class="pager-code" id="source-programs"><summary>Run the independent search through all sixteen procedures</summary>

```ebo
...std::prelude.
catalog = [(approval: a, scope: s, window: w)
    for a in ["any", "same"] for s in ["service", "class"]
    for w in ["skip", "start", "whole", "ordered"]].
example(same, kind, start, end, wanted) =
    (same: same, kind: kind, start: start, end: end, wanted: wanted).
cases = [
    example(true, true, 137, 147, true),
    example(false, true, 137, 147, false),
    example(true, false, 137, 147, false),
    example(true, true, 161, 171, false),
    example(true, true, 151, 161, false),
    example(true, true, 139, 130, false)
].
accept(p, r) = {
    ticket = p::approval == "any" | r::same.
    kind = p::scope == "service" | r::kind.
    begins = 120 <= r::start & r::start < 160.
    interval = if(p::window == "skip", true,
        begins & (p::window == "start" | r::end <= 160)).
    ticket & kind & interval & (p::window != "ordered" | r::start < r::end)
}.
keep(n) = [p for p in catalog if count([i for i in std::nn::arange(n)
    if accept(p,cases[i]) != cases[i]::wanted]) == 0].
result = (survivors: [count(keep(i)) for i in [1,2,3,4,5,6]],
          candidates: keep(6)).
```

</details>

Remove `"ordered"` from the catalog and leave all six examples in place. The last count falls to zero. That’s a different failure from running out of search budget. In one case we finished looking and the vocabulary couldn’t express the repair. In the other we stopped before we knew.

The new candidate still passed the original 24 checks. I also tried seven boundary cases with a valid approval and class. It rejected zero length at opening, an interval running backwards, a start before opening, an overrun and zero length at closing. It accepted the full window and the last minute. Those are regression checks after the defect was known. They are not a reserved evaluation on new operators or real incidents.

### What I’d let the system keep

I’d retain the candidate as a proposed pure predicate with a narrow contract. Here is an example of the information I’d require before even considering reuse.

```text
Input       one tenant, one change revision, one normalized alert,
            absolute start and end times on the same clock
Output      eligible, ineligible, or insufficient evidence
Requires    trustworthy scope binding and explicit change approval
Effects     none
Evidence    originating failure, candidate catalog, six examples,
            baseline comparison, boundary cases and known omissions
Invalid if  field meanings change, a required source is withdrawn,
            or target semantics differ from the qualified task
Rollback    disable this candidate and revert to the last reviewed path
```

The Boolean program above assumes complete inputs. A production wrapper would supply the third outcome for missing or untrusted inputs. A registry entry would also need immutable implementation and evidence references, a qualification decision and the identity of the reviewer responsible for making it eligible for use.

This gives me a precise answer to “what did the machine learn?” In one experiment it found a supported distinction in past observations. In another it selected a read by evaluating competing futures. In the third it constructed possible procedures from supplied operators and I used an independent harness to filter them. I supplied the missing time operation. There was no autonomous deployment, model training or discovery of the meaning of production approval.

What’s portable is the testable procedure and its limits. The next incident has to supply its own current facts, proof, authority and receipts. I would never put a previous grant in a reusable skill.

## Would I give this agent the pager now?

Here’s the question I’d ask in a design review. Keep the two tickets, two alerts and the commander’s grant exactly as they were at 02:17. Install our corrected rule. How many new silences can this agent create?

**Zero.**

| Proposed ten-minute mute | Covered by an approved change? | Within the commander’s grant? | New operation |
| --- | --- | --- | --- |
| Checkout · High 5xx | No | Yes | None |
| Search · Index lag | Yes | No | None |

Earlier I promised to leave search alone. Now I’m telling you I won’t let the agent mute search. Those answers fit together. An existing silence installed by the search team for its rebuild can remain justified. The checkout agent has no business creating a second one. If the search team never installed a silence, the right answer may be to page them after all. The first demo answers the maintenance question. The provider inventory tells us what’s actually installed.

There’s a good integration test hiding here. A batch evaluator might ask “did any row have approval?” and “did any row have a grant?” and get two true answers. A single misplaced reduction across the batch would reintroduce the exact bug we found in the ticket join, this time across two security domains. I’d keep this pair in the gateway tests even if every component passed its own suite.

### What I would put on the request path

Here’s how I’d connect the experiments in a service. This is application pseudocode. The calls describe responsibilities an implementer has to supply. The small maintenance proof above covers one part of one check.

```text
evaluate(authenticated_session, proposed_mute):
    actor   = resolve_workload_and_delegation(authenticated_session)
    request = normalize_to_provider_selector(proposed_mute, actor.tenant)
    view    = pin_current_inputs(actor.tenant, request)
    policy  = load_reviewed_policy(view.policy_revision)

    goal    = eligibility_for_this_exact_request(request)
    answer  = evaluate_in_ebo(view.facts, policy, goal)
    support = check_against(view, policy, goal, answer.evidence)
    bounds  = check_ticket_and_provider_scope(view, request, answer.witness)
    grant   = check_current_delegation(actor, request, clock.now())

    if any check is missing, failed, ambiguous or over budget:
        record_attempt_and_leave_normal_paging_enabled()
        return no_new_mute

    in one local transaction:
        require_current(view.revisions, actor.grant_revision)
        save_decision_and_inputs(request, actor, view, answer, bounds, grant)
        enqueue_once(decision_id, operation_key, immutable_request)
```

A failed version check aborts that transaction. I’d record the superseded attempt separately and decide whether the request is still timely enough to evaluate again. The worker has its own checks at dispatch. An external grant that can change outside my database still needs enforcement at the receiver or an explicit bound on how long an old authorization could work.

I want one positive control too. Give a search operator an independent, valid grant for the index-lag alert, keep CHG-4821 approved, use 02:17–02:27, and start with no matching silence. With complete inputs and all checks passing, I expect one intent. Retry its delivery with the same key. I expect at most one installed silence from a receiver that honors the key. Change only the alert to `DiskFull` and I expect no intent. These are acceptance tests for the proposed integration.

### What I would keep off that path

I can stop Ebobo during a deployment and still evaluate the reviewed rule. I can also lose the telemetry exporter and still reconstruct the decision from the stored inputs. I would test both failure modes.

If the provider times out, the situation changes. I have a decision and an operation key, and I’m missing an observation. I can give the investigator a bounded set of authorized reads. Each result comes back with its scope and revision. A recommendation to review removal goes to a separately authorized handler. If the investigator can’t resolve the case, the incident remains open with a named owner and a deadline. The ordinary escalation path has to work during that outage too.

Afterward, I can take the failed case out of the incident queue, remove sensitive fields, preserve the relationships that made the bug possible, and use it to distinguish candidate procedures. Only a reviewed release changes the rule on the request path. That separation is what lets me run fairly adventurous experiments with the same incident that taught me to be conservative about the pager.


## What would persuade me to deploy this?

First I’d answer three questions about the system I already have.

| If you have this problem | The first useful change | What could make me stop there |
| --- | --- | --- |
| Deleted information keeps coming back | Immutable source revisions, recorded inputs, a generation check on publish and retrieval, a clean rebuild for comparison. | One small authoritative table and a cheap rebuild may be all you need. |
| Incident reports contain plausible stories | A mandatory tool boundary, normalized requests and a durable record of the actual checks. | A simple policy owned and replayed by the same service may be easier to audit directly. Add portable proofs where a second verifier earns its cost. |
| Every agent framework needs a custom integration | Normalize the authenticated actor, delegation, request and outcome once. Export the fields each framework understands. | If a provider exposes only a shared credential and no attributable receipt, document that limit before promising per-agent attribution. |
| Correcting data doesn’t undo real work | Store the provider handle, ownership, versions and compensation policy. Rehearse unknown outcomes. | Some actions have no safe automatic inverse. Keep human approval or restrict the tool. |

### A pilot I could actually reject

I’d pick one reversible tool and replay a historical set of incidents with the outbound adapter disabled. Include approved changes, emergency edits, overlapping owners, stale inputs and cases that should be denied. Save the input versions before tuning anything. Have the on-call team label expected actions and scope independently of the old agent’s explanation. Keep a later period for the final comparison.

I’d compare the existing path, a small deterministic gateway using the existing database, and the same gateway with independently checked evidence. Give all three the same proposals, facts and permission model. The extra checker may add no decision accuracy at all. Its potential value is independent verification and the ability to reject a mismatched claim. I want to know what that costs.

| Test | What I’d measure or require |
| --- | --- |
| Withdraw one source | Compare incremental output with a clean rebuild by exact alert, scope, duration and surviving inputs. Count required changes missed and unrelated decisions damaged separately. |
| Lose a dependency edge or publish a late summary | Detect divergence or block use of the old generation. Measure time until no withdrawn revision reaches a new prompt or decision, separately from time to finish rebuilding. |
| Replay evidence against another alert, tenant, revision or policy | No mismatched acceptance in the fixture suite. Distinguish unsupported, invalid, unavailable and over-budget results. |
| Revoke the grant between enqueue and send | Count rejected sends and effects that still committed. Measure the interval between revocation and enforcement at the actual receiver. |
| Crash before commit, after commit, after send and after receipt | Count missing decisions, duplicate effects and unknown operations. Every unresolved operation needs an owner and an age. |
| Turn off telemetry, then upgrade the exporter | Recover every sampled test case from the decision history with export disabled. Compare the joins after re-enabling each exporter. |
| Load the busiest partition | Measure p50, p95 and p99 added admission time, verifier time, storage per decision, queue lag, invalidation fan-out, rebuild CPU and the fraction of cases sent for human review. |

A few numbers need denominators. “No unsafe mutes” is easy if the system refuses everything. I’d report the fraction of independently justified mutes admitted, unsupported mutes admitted, good actions lost, unrelated decisions changed and cases where we lack enough evidence to judge. I’d separate those rates from how often the evidence checker agreed with its own policy.

I’d run the next version in shadow mode with no provider credential, then a narrowly scoped canary with an independent emergency path. Before giving it production rights I’d agree on a latency budget, a maximum residual silence window and who owns unresolved effects. Those values belong to the service. I haven’t measured them here.

If a critical tool can bypass the gate, if an old worker can silently republish withdrawn facts, or if the provider leaves us unable to bound a dangerous silence, I’d keep that action out of autonomous execution. A better trace won’t change any of those answers.

## At 02:19

Here’s the incident report I’d like to read. This is one possible ending to the fictional incident, assuming the provider confirmed removal. The experiments above replay individual branches of that incident.

> Checkout was still failing. Event 381 repeated the fingerprint of event 377. The rule that permitted suppression used the staging handoff and the alert’s service binding. The repeat wasn’t a premise.
>
> The grant covered the request. The rule accepted staging evidence for production. We withdrew that handoff, blocked its old revision and verified that search still had its own approved change.
>
> The provider confirmed removal of silence `sil-812`. Checkout was still failing, so we paged the current on-call engineer. Delivery has been confirmed. Human acknowledgment is pending.

If a model had written that explanation, I still wouldn’t know why it chose the word “duplicate.” I know which change to make, which page we missed and which engineer I can leave asleep.

And I have a test for tomorrow. Approve the search rebuild. See what happens to checkout.

*All experiments use synthetic data. Thirteen editable Ebo programs run locally. The certificate, SQL and reference tables come from separate runs. In the live edition Ebobo runs the investigation, forecast and candidate construction on the server. The independent search control runs in Ebo in your browser. The gateway, identity integration and provider recovery protocol are design examples. I used AI assistance in drafting the article and building the examples.*
