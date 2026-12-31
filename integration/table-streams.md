# Streaming tables with ebo app io

Add `batchSize` to a [Csv](csv/stream.ebo) or [Postgres](postgres/stream.ebo) request to process a table incrementally. The existing grant for that provider still applies. Omitting the field preserves the one-shot API.

Choose an integer from 1 through 65,536. This is a maximum. A batch also stops at 131,072 cells or 8 MiB of row data. CSV uses input bytes. PostgreSQL counts cell text plus one byte per cell. A record that cannot fit fails the run. Memory also includes columns, parser buffers, one record of lookahead, Ebo values, serialization and whatever state the program keeps.

Each callback receives the following fields.

| Field | Meaning |
| --- | --- |
| `reply::value::columns` | Ordered column names repeated in every batch |
| `reply::value::rows` | Positional rows, with text cells and SQL nulls |
| `reply::value::done` | True on the final batch, including an exact multiple of the batch size |
| `reply::ordinal` | Zero-based observation number within the run |
| `reply::digest` | Digest of the batch value |

An empty table produces one final batch with zero rows. There is no extra empty batch after a nonempty result.

Return a normal value to print one result per batch and continue with the current state. For example, the following callback emits the rows as a JSON array inside each result envelope.

```ebo
pub resume(state, reply) = reply::value::rows.
```

For a running total, use the request's initial `state` and return `(tag: "Continue", state: next)` to skip printing intermediate results. Return the final result when `done` is true. Returning `Continue` on the last batch is an error. To stop early and print a result, return `(tag: "Done", value: result)`. Keep the state small and consume stdout incrementally.

The host reads the next batch only after the program handles the previous one. A malformed record or database error can occur after earlier output has been printed. Check the command's exit status. With `--record FILE`, every batch is saved, including those handled silently. The log contains the data and grows with the input. Use `--replay FILE` without grants to replay it. Changing the request, including its batch size, invalidates replay.
