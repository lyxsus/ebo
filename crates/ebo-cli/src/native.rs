//! Generate a native scalar executable only from independently verified registers.
use crate::app::Result;
use std::{fs, io::Write, process::Command};

pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, dest] = args.as_slice() else {
        return Err("native FILE DEST".into());
    };
    let source = ebo_code::command::read_source(file)?;
    let wire = ebo_runtime::compiler::compile(&source)?;
    let verified = ebo_code::verify(&source, wire.as_bytes())?;
    let reference = verified.execute()?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("scalar");
    let mut child = Command::new("rustc")
        .args([
            "--edition=2021",
            "--crate-name",
            "ebo_scalar",
            "-C",
            "overflow-checks=yes",
            "-O",
            "-",
            "-o",
        ])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let sent = child
        .stdin
        .take()
        .unwrap()
        .write_all(verified.native_source().as_bytes());
    let status = child.wait().map_err(|e| e.to_string())?;
    sent.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("native compile failed".into());
    }
    let out = Command::new(&path).output().map_err(|e| e.to_string())?;
    let expected = reference
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| reference.to_string());
    if !out.status.success() || out.stdout != format!("{expected}\n").as_bytes() {
        return Err("native overflow or mismatch".into());
    }
    let dest = std::path::Path::new(dest);
    let mut temp =
        tempfile::NamedTempFile::new_in(dest.parent().unwrap_or_else(|| std::path::Path::new(".")))
            .map_err(|e| e.to_string())?;
    std::io::copy(
        &mut fs::File::open(&path).map_err(|e| e.to_string())?,
        &mut temp,
    )
    .map_err(|e| e.to_string())?;
    temp.as_file()
        .set_permissions(
            fs::metadata(&path)
                .map_err(|e| e.to_string())?
                .permissions(),
        )
        .map_err(|e| e.to_string())?;
    temp.persist_noclobber(dest).map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::json!({"receipt":verified.receipt(),"value":reference})
    );
    Ok(true)
}
