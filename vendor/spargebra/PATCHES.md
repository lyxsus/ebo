This is spargebra 0.4.9 from crates.io (Oxigraph developers, MIT or Apache-2.0),
changed so that these W3C SPARQL tests pass:

- `true` and `false` are read in any case.
- `<` or `<=` that begins a well formed `<...>` is that IRI, never the operator.
- CONSTRUCT may have GROUP BY.
- A SELECT expression may read the variables of the ones before it.
- The subject of a triple term in an expression is an IRI or a variable.
- Aggregates cannot be nested.

Drop this copy when a release of spargebra covers them.
