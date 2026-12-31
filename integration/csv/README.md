# Read CSV files from Ebo

From the Ebo repository root, build the CLI and grant the program access to one CSV file.

```sh
cargo build --locked -p ebo-cli --bin ebo
target/debug/ebo app io integration/csv/read.ebo '"input"' \
  --grant Csv input integration/csv/example.csv | jq '.result'
```

Replace `integration/csv/example.csv` with your file path. Use `jq '.result.columns'` to list only the column names.

```json
{
  "columns": ["id", "label", "notes"],
  "rows": [["001", "Tea, green", ""], ["002", "Coffee", "Say \"hello\""]]
}
```

The adapter uses `std::csv::parseCsv` and returns the same ordered `columns` and positional `rows` as the PostgreSQL adapter. All CSV cells are text. Duplicate column names, empty fields and leading zeros are preserved. Quoted cells can contain commas, doubled quotes and line breaks. Rows must have equal widths.

By default, the first record supplies the column names. For headerless files, set `header: false` in the request to keep every record and generate `column1`, `column2` and so on.

```ebo
pub request(key) = (kind: "Csv", key: key, header: false, state: "read").
```

An empty file yields two empty lists. The adapter accepts regular UTF-8 files up to 8 MiB and 65,536 records including the header. It reads the whole file into memory. A receipt recorded with `--record` includes the parsed data and can be replayed without granting file access.

## Stream large files

```sh
target/debug/ebo app io integration/csv/stream.ebo '"input"' \
  --grant Csv input path/to/large.csv | jq '.result'
```

The [streaming example](stream.ebo) counts rows in batches of up to 4,096, with no whole-file row or byte limit. It reads complete records, so a quoted newline stays inside its field. The header is consumed once. Set `header: false` for generated column names. A single CSV record including its encoded delimiters and line ending must fit in 8 MiB and have at most 65,536 fields.

See the [shared streaming interface](../table-streams.md) for batch output, accumulation and replay.
