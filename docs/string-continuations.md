# String continuations

A backslash immediately followed by a physical LF or CRLF continues a quoted string without adding a newline to its value. ASCII spaces and tabs immediately following that physical newline are indentation, not part of the value:

```ebo
:: = <urn:example:continuation:>.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.

class Example {
    rdfs::comment
        "A long description can continue on the next line without \
            changing its RDF literal value."
}.
```

The space before the backslash in this example is significant. No space or other character is inserted automatically. To represent leading spaces after the physical continuation, use an explicit `\u0020` escape, or keep the significant whitespace before the continuation. Existing JSON-style escapes keep their meanings: `\n` produces a real newline in the value, `\\` produces a literal backslash, and `\"` produces a literal quote. An unescaped physical newline in an ordinary quoted string still fails lexical validation. This is distinct from an actual newline escape, and it does not alter Unicode or the literal's language or datatype suffix.

Explicit continuation is supported for quoted source strings; their existing semantic decoders receive the identical normalized spelling.

The formatter targets 120 columns. It continues a long RDF string literal after a word where it can, keeps its JSON escapes, and never splits a character, an escape or a surrogate pair. It leaves IRIs, paths, program strings and byte literals as they are.
