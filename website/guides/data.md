# Write facts that travel

Bo has two jobs and two roles. You want to send that record to another system without deciding on a table layout first.

## Read a record as sentences

An RDF **triple** has a subject, a property and a value. In `bo employer lab.` the three are Bo, the employer relation, and the lab. A graph is a set of these triples. The record below groups six of them around one subject.

<!--visual:record-->

A colon adds a class, so `bo: Reviewer.` says Bo belongs to the class Reviewer. A comma adds another class or value. A semicolon starts another property. A period ends the whole statement. Line breaks are for readers.

## Give names an address

```ebo dataset
:: = <https://example.org/people/>.
org:: = <https://example.org/org/>.
bo: Researcher, Reviewer {
    name "Bo"@en;
    employer org::lab, org::west
}.
```

Run this as data. In the TriG output, look for **five triples**. Bo’s name is a literal with a language tag. The lab is a resource named by an IRI, an identifier that can travel between files.

Remove the final slash from the `org::` declaration and inspect the employer. Ebo appends `lab` exactly as written. It will happily produce `https://example.org/orglab`. [Here’s why it doesn’t insert a slash.](why-data.html#why-exact-concatenation)

## Preserve order or share an unnamed thing

A passenger goes from the port to the museum and back. The departure and arrival use the same gate.

```ebo dataset
:: = <urn:trip:>.
trip {
    stops [port, museum, port];
    leavesFrom _:gate;
    arrivesAt _:gate;
    ticket { seat "4B" }
}.
_:gate number 2.
```

Look for repeated links to one blank node in the export. A **blank node** identifies something within this dataset without giving it a permanent name. The inline ticket gets a fresh node. The list gets a chain of three cells, one per position.

> **Try the tempting shortcut.** Change the stops to `stops port, museum, port`. Only two distinct stop values survive. There’s no longer a first stop or a return trip.

## Say who made a claim

```ebo dataset
:: = <urn:directory:>.
rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
graph survey { bo employer lab. }.
graph pending {}.
claim {
    rdf::reifies <<(bo employer west)>>;
    source form
}.
```

The dataset has a default graph and **two named graphs**. The survey asserts the lab job. The default graph describes a claim about West. Quoting that triple lets you discuss it without adding a job. The pending graph has a name even while empty.

For a larger record, inspect [typed literals and duplicate assertions](playground.html#data/identity.ebo) or [the same blank node in two feeds](playground.html#data/sources.ebo). To keep derived facts and their reasons too, [save a graph with its proofs](saving.html). Choose [lossless round-trip or RDF export](#try-the-two-round-trips) based on what your reader must preserve.
