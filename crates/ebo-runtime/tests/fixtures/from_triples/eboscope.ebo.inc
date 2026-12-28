# Frozen legacy helpers and assembler from eboscope/src/eboscope/blank-app-v1/compose.ebo at 1449a8af73bf90b490fefe4834042ba1fb2a9486.
# Unrelated bindings and imports omitted. Keep independent of native construction.
# Pure graph program synthesis from a separately qualified typed interface goal.
# No natural-language goal guessing, effects, source discovery, or arbitrary code execution.
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
...std::collections.
...std::math.
...std::text.
...std::json::{toJson}.
...std::nn::{arange}.

uxNamespace = "urn:eboscope:ux:".
rdfType = "<http://www.w3.org/1999/02/22-rdf-syntax-ns#type>".

safeId(identifier) = require(
    matchesRegex(identifier, "^[a-zA-Z][a-zA-Z0-9-]{0,79}$"),
    identifier,
    message: "bounded UX node identifier"
).

iri(identifier) = format("<", uxNamespace, safeId(identifier), ">").

typed(subject, kind) = format(iri(subject), " ", rdfType, " ", iri(kind), ". ").

link(subject, predicate, target) = format(iri(subject), " ", iri(predicate), " ", iri(target), ". ").

literal(subject, predicate, value) = require(
    count(codepoints(value)) <= 160,
    format(iri(subject), " ", iri(predicate), " ", toJson(value), ". "),
    message: "bounded UX literal"
).

natural(subject, predicate, value) = require(
    value >= 0 & value <= 1000000,
    format(iri(subject), " ", iri(predicate), " ", value, ". "),
    message: "bounded UX ordinal"
).

boolean(subject, predicate, value) = format(
    iri(subject),
    " ",
    iri(predicate),
    " ",
    if(value, "true", "false"),
    ". "
).

assemble(parts) = {
    # Only fixed grammar and escaped typed literals are linked.
    chunks = [
        join(
            [
                parts[index] for index in arange(count(parts)) if index >= offset & index < offset + 4
            ],
            ""
        ) for offset in arange(count(parts)) if offset == 4 * floor(offset / 4)
    ].
    step(graphState, index) = {
        source = format("pub run() = graph { ", chunks[index], " } .").
        addition = invokeGraph(
            reflect(parseProgram(source)),
            "run",
            [],
            (inputs: [], output: "Graph", fuel: 100000)
        ).
        dataset(graphState, addition)
    }.
    iterate(graph {}, count(chunks), step)
}.
