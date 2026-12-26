# Bounded JSON Schema

A reusable pure Ebo subset extracted from the existing OpenAPI
integration. Use unsupported(doc, schema) before problems(doc, schema,
value) if reading a supported OpenAPI 3.1 contract. The permitted
reference syntax is local to that document; no reference can trigger
network or file I/O.

For portable model outputs and tool contracts, closed(schema) and
closedObject(schema) recognize a stricter subset: explicitly typed
values, required object fields, no extra properties, and typed array
items. validate(schema, value) refuses unsupported contracts and
returns exact structural problems. Unknown JSON keywords are not
silently accepted as verified rules. The native parser preserves
exact numbers, distinguishes null from a missing property and rejects
duplicate object keys.

A passing shape verifies structure, not the truth of the value.
