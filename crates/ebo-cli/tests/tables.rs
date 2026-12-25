//! Programs import Parquet and Arrow files.
use std::process::Command;
use std::sync::Arc;

use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray};

#[test]
fn parquet_and_arrow_files_import_as_rows() {
    let names: ArrayRef = Arc::new(StringArray::from(vec![Some("a"), None, Some("c")]));
    let numbers: ArrayRef = Arc::new(Int64Array::from(vec![1, 2, 9007199254740993]));
    let batch = RecordBatch::try_from_iter([("name", names), ("n", numbers)]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str| std::fs::File::create(dir.path().join(name)).unwrap();

    let mut parquet =
        parquet::arrow::ArrowWriter::try_new(file("t.parquet"), batch.schema(), None).unwrap();
    parquet.write(&batch).unwrap();
    parquet.close().unwrap();
    let mut arrow = arrow_ipc::writer::FileWriter::try_new(file("t.arrow"), &batch.schema()).unwrap();
    arrow.write(&batch).unwrap();
    arrow.finish().unwrap();
    let mut stream =
        arrow_ipc::writer::StreamWriter::try_new(file("t.arrows"), &batch.schema()).unwrap();
    stream.write(&batch).unwrap();
    stream.finish().unwrap();

    for name in ["t.parquet", "t.arrow", "t.arrows"] {
        let program = dir.path().join("main.ebo");
        std::fs::write(
            &program,
            format!(
                "...std::prelude.\ndata = import(\"./{name}\").\n\
                 result = [sum(map(r => r::n, data::rows)), data::rows[2]::name].\n"
            ),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["run", "--select", "result"])
            .arg(&program)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8([out.stdout, out.stderr].concat()).unwrap(),
            "result = [9007199254740996, \"c\"]\n",
            "{name}"
        );
    }
}
