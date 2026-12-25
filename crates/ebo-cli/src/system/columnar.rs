//! Parquet and Arrow files as modules. `import("./sales.parquet")` gives a
//! module whose `rows` are records of the columns, read as their JSON.
use arrow_array::RecordBatch;
use arrow_ipc::reader::{FileReader, StreamReader};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use std::io::Cursor;

/// Rows of JSON that one file may hold.
const MOST: usize = 32 * 1024 * 1024;

fn batches(path: &str, data: &[u8]) -> Result<Vec<RecordBatch>, String> {
    let said = |e: &dyn std::fmt::Display| format!("cannot read {path}: {e}");
    if path.ends_with(".parquet") {
        let data = bytes::Bytes::copy_from_slice(data);
        let reader = ParquetRecordBatchReaderBuilder::try_new(data)
            .and_then(|b| b.build())
            .map_err(|e| said(&e))?;
        return reader.map(|b| b.map_err(|e| said(&e))).collect();
    }
    // An Arrow file starts with its magic bytes; a stream does not.
    if data.starts_with(b"ARROW1") {
        let reader = FileReader::try_new(Cursor::new(data), None).map_err(|e| said(&e))?;
        return reader.map(|b| b.map_err(|e| said(&e))).collect();
    }
    let reader = StreamReader::try_new(Cursor::new(data), None).map_err(|e| said(&e))?;
    reader.map(|b| b.map_err(|e| said(&e))).collect()
}

/// The source text of the module that a table file stands for.
pub fn module(path: &str, data: &[u8]) -> Result<String, String> {
    let mut writer = arrow_json::WriterBuilder::new()
        .with_explicit_nulls(true)
        .build::<_, arrow_json::writer::JsonArray>(Vec::new());
    for batch in batches(path, data)? {
        writer
            .write(&batch)
            .map_err(|e| format!("cannot read {path}: {e}"))?;
        if writer.get_ref().len() > MOST {
            return Err(format!("{path} holds more than 32 MiB of rows"));
        }
    }
    writer.finish().map_err(|e| e.to_string())?;
    let rows = String::from_utf8(writer.into_inner()).map_err(|e| e.to_string())?;
    let rows = if rows.is_empty() { "[]" } else { &rows };
    let literal = serde_json::to_string(rows).map_err(|e| e.to_string())?;
    Ok(format!(
        "{{ parseJson }} = std::json.\npub rows = parseJson({literal}).\n"
    ))
}
