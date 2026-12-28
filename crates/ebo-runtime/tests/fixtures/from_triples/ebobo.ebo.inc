# Frozen legacy helpers and assembler from ebobo/src/ebobo/research/active/graph.ebo at 440d796c4dad510e1cf9ab14fd9826124b54c6b9.
# Unrelated bindings and imports omitted. Keep independent of native construction.
# Typed RDF evidence ingress and immutable event projection, bounded safe literals.
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
...std::collections.
...std::math.
...std::text.
...std::nn.
ns = "urn:ebobo:research:".

safe(subjectIri) = matchesRegex(subjectIri, "^[A-Za-z0-9_.:/|-]{1,256}$").

node(subjectIri) = require(
    safe(subjectIri),
    format("<", ns, "active:", subjectIri, ">"),
    message: "unsafe RDF node"
).

pred(predicateKey) = require(
    safe(predicateKey),
    format("<", ns, predicateKey, ">"),
    message: "unsafe RDF predicate"
).

iri(subjectIri) = format(ns, "active:", subjectIri).

str(subjectIri, predicateKey, literalValue) = require(
    literalValue == "" | safe(literalValue),
    format(node(subjectIri), " ", pred(predicateKey), " \"", literalValue, "\". "),
    message: "unsafe literal"
).

num(subjectIri, predicateKey, literalValue) = require(
    literalValue == floor(literalValue) & literalValue >= 0 & literalValue <= 10000,
    format(node(subjectIri), " ", pred(predicateKey), " ", literalValue, ". "),
    message: "unsafe integer"
).

link(subjectIri, predicateKey, literalValue) = format(
    node(subjectIri),
    " ",
    pred(predicateKey),
    " ",
    node(literalValue),
    ". "
).

typ(subjectIri, caseNode) = format(
    node(subjectIri),
    " <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> ",
    pred(caseNode),
    ". "
).

assemble(parts) = {
    step(rdfGraph, i) = {
        source = format("pub run() = graph { ", parts[i], " }.").
        sub = invokeGraph(
            reflect(parseProgram(source)),
            "run",
            [],
            (inputs: [], output: "Graph", fuel: 100000)
        ).
        dataset(rdfGraph, sub)
    }.
    iterate(graph {}, count(parts), step)
}.
