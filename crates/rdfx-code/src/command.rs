//! Bounded file adapters shared by the two command-line entry points.
use crate::{MAX_BYTES, Result, source, verify};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read},
};

fn read(file: &str, bytes: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut buf = vec![];
    bytes
        .take(limit as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("{file}: {e}"))?;
    if buf.len() > limit {
        return Err(format!("{file} exceeds {limit} bytes"));
    }
    Ok(buf)
}

fn open(file: &str) -> Result<File> {
    File::open(file).map_err(|e| format!("{file}: {e}"))
}

pub fn read_source(file: &str) -> Result<String> {
    String::from_utf8(read(file, open(file)?, source::MAX_BYTES)?)
        .map_err(|e| format!("{file}: {e}"))
}

pub fn run(args: &[String]) -> Result<Value> {
    let (source, path, run) = match args {
        [source, path] => (source, path, false),
        [source, path, flag] if flag == "--run" => (source, path, true),
        _ => return Err("expected SOURCE ARTIFACT|- [--run]".into()),
    };
    let source = read_source(source)?;
    let bytes = if path == "-" {
        read("stdin", io::stdin().lock(), MAX_BYTES)?
    } else {
        read(path, open(path)?, MAX_BYTES)?
    };
    let program = verify(&source, &bytes)?;
    let mut receipt = program.receipt();
    if run {
        receipt["value"] = program.execute()?;
    }
    Ok(receipt)
}
