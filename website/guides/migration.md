# Move an RDFx project to Ebo

If your files already end in `.ebo`, you can skip this page. The change of name kept the language grammar and evaluation rules. It did change filenames, command names, wire identifiers and the inputs to some integrity checks.

## Rename a source project

1. Keep a working copy of the original project and its reader. Record the answer and explanation for one familiar query.
2. Change source and data filenames to `.ebo`. Update the path inside each `import` or `load` that refers to a renamed file. Keep ordinary RDF vocabulary IRIs unchanged unless the vocabulary itself has moved.
3. Use `ebo.json` for the project manifest and regenerate content pins for files whose bytes changed. [Install Ebo](install.html) and update the editor’s language ID and executable path.
4. Run [syntax, link and type checks](cli.html) before repeating the query. Compare both the answer and the facts supporting it.

A module path says where the reader can find a file. A vocabulary IRI says which resource a name designates. Changing the first does not require changing the second. [See how Ebo keeps them separate](modules.html).

## Keep old evidence readable

Avoid a project-wide text substitution over journals, packets and proofs. A change to a byte can invalidate the identity of a record and every later record that depends on it.

Export a dataset with the reader that created it. Check its [graph names, literal forms and shared blank nodes](data.html) on import. A new store begins a new history. Preserve the old one for earlier receipts and provenance. Reissue proofs against the intended Ebo source and update both sides of an exchange before sending new frames.
