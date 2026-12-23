//! One file that holds the runtime and a bundled program. It is a copy of this
//! executable with the program appended, so building one needs no compiler.
//! The program gets no files, graphs or network. On macOS the program goes
//! inside the signed part of the file, and the copy is signed again.
use crate::{app::Result, macho};
use ebo_modules::{KindOfBinding, Program, content_id};
use ebo_runtime::{
    program::{
        Value,
        native::{self, Type},
        vm::Prepared,
    },
    tensor::{Float, Precision},
};
use serde_json::Value as Json;
use std::{
    ffi::OsStr,
    fs::File,
    io::{BufRead, Read, Seek, SeekFrom, Write},
    path::Path,
    process::{Command, Stdio},
};

/// Ends a packaged executable, after the bundle, its digest and its length.
/// Only a signature can follow it.
const MAGIC: &[u8; 8] = b"EBOAPP01";
/// The same, for a file that runs one function. The payload is then the
/// function's name, a line break and the bundle.
const FUNCTION: &[u8; 8] = b"EBOFN001";
const DIGEST: usize = 64;
const TRAILER: usize = DIGEST + 8 + MAGIC.len();
const LARGEST: u64 = 64 << 20;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(super) fn build(path: &str, out: &str) -> Result<bool> {
    let bundle = crate::bundle::collect(path)?;
    bundle.link()?;
    let payload = serde_json::to_vec(&bundle).map_err(err)?;
    let out = Path::new(out);
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = tempfile::tempdir_in(parent.unwrap_or(".".as_ref())).map_err(err)?;
    let file = dir
        .path()
        .join(out.file_name().ok_or("the output needs a file name")?);
    write(&payload, MAGIC, &file)?;
    // Start it once before publishing. A system can refuse a changed binary.
    let started = Command::new(std::path::absolute(&file).map_err(err)?)
        .stdout(Stdio::null())
        .status()
        .map_err(|e| format!("the packaged executable does not start: {e}"))?;
    if !started.success() {
        return Err(format!("the packaged executable does not start: {started}"));
    }
    std::fs::hard_link(&file, out).map_err(err)?;
    println!(
        "{}",
        serde_json::json!({"sources":bundle.units.len(),"sha256":content_id(&payload)})
    );
    Ok(true)
}

/// Write an executable at `file` that runs one function of a program. Return
/// the program as the file carries it, which names sources as a bundle does.
pub(super) fn function(path: &str, name: &str, file: &Path) -> Result<Program> {
    let bundle = crate::bundle::collect(path)?;
    let program = bundle.link()?;
    let mut payload = format!("{name}\n").into_bytes();
    serde_json::to_writer(&mut payload, &bundle).map_err(err)?;
    write(&payload, FUNCTION, file)?;
    Ok(program)
}

/// Copy this executable to `file` and add the payload to the copy.
fn write(payload: &[u8], magic: &[u8; 8], file: &Path) -> Result<()> {
    if payload.len() as u64 > LARGEST {
        return Err("the program is larger than 64 MiB".into());
    }
    let runtime = std::env::current_exe().map_err(err)?;
    // This also copies the permissions.
    std::fs::copy(&runtime, file).map_err(err)?;
    let mut tail = payload.to_vec();
    tail.extend_from_slice(content_id(payload).as_bytes());
    tail.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    tail.extend_from_slice(magic);
    attach(file, &tail)
}

/// Add the program to the copy of the runtime at `file`.
fn attach(file: &Path, tail: &[u8]) -> Result<()> {
    let mut magic = [0; 4];
    File::open(file)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(err)?;
    if !macho::is_macho(&magic) {
        let mut end = std::fs::OpenOptions::new()
            .append(true)
            .open(file)
            .map_err(err)?;
        return end.write_all(tail).map_err(err);
    }
    codesign(&["--remove-signature".as_ref()], file)?;
    let mut image = std::fs::read(file).map_err(err)?;
    macho::append(&mut image, tail)?;
    std::fs::write(file, image).map_err(err)?;
    let name = file.file_name().ok_or("the output needs a file name")?;
    let sign = ["--sign", "-", "--identifier"].map(OsStr::new);
    codesign(&[sign[0], sign[1], sign[2], name], file)
}

fn codesign(args: &[&OsStr], file: &Path) -> Result<()> {
    let out = Command::new("/usr/bin/codesign")
        .args(args)
        .arg(file)
        .output()
        .map_err(|e| format!("cannot run codesign: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("codesign failed: {}", why.trim()));
    }
    Ok(())
}

/// What a packaged executable carries.
pub(super) struct Carried {
    pub program: Program,
    /// The one function that the file runs.
    pub function: Option<String>,
}

/// The program carried by the running executable, if it is a packaged one.
pub(super) fn embedded() -> Result<Option<Carried>> {
    let Ok(mut file) = std::env::current_exe().and_then(File::open) else {
        return Ok(None);
    };
    let size = match macho::signature(&mut file).map_err(err)? {
        Some(start) => start,
        None => file.metadata().map_err(err)?.len(),
    };
    let mut trailer = [0; TRAILER];
    if size < TRAILER as u64 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(size - TRAILER as u64))
        .map_err(err)?;
    file.read_exact(&mut trailer).map_err(err)?;
    let kind = &trailer[DIGEST + 8..];
    if kind != MAGIC && kind != FUNCTION {
        return Ok(None);
    }
    let damaged = || "the packaged program is damaged".to_string();
    let length = u64::from_le_bytes(trailer[DIGEST..DIGEST + 8].try_into().unwrap());
    if length > LARGEST || length + TRAILER as u64 > size {
        return Err(damaged());
    }
    file.seek(SeekFrom::Start(size - TRAILER as u64 - length))
        .map_err(err)?;
    let mut payload = vec![0; length as usize];
    file.read_exact(&mut payload).map_err(err)?;
    if content_id(&payload).as_bytes() != &trailer[..DIGEST] {
        return Err(damaged());
    }
    let mut bundle = &payload[..];
    let mut function = None;
    if kind == FUNCTION {
        let end = payload
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(damaged)?;
        function = Some(String::from_utf8(payload[..end].to_vec()).map_err(err)?);
        bundle = &payload[end + 1..];
    }
    let program = ebo_runtime::artifact::load(bundle)?;
    Ok(Some(Carried { program, function }))
}

fn usage(program: &Program) -> String {
    let entry = program.module(0);
    let mut out = String::from(
        "Usage: FUNCTION JSON_ARRAY, or FUNCTION - [--report] to read one JSON array per line\n\nFunctions:\n",
    );
    for &id in entry.locals.values() {
        let b = program.binding(id);
        if b.kind == KindOfBinding::Function {
            let parameters = b.parameters();
            let names = parameters.iter().map(|p| p.text()).collect::<Vec<_>>();
            out.push_str(&format!("  {}({})\n", b.name.text(), names.join(", ")));
        }
    }
    out
}

/// Run one call, or one call for each line of standard input.
pub(super) fn serve(program: &Program, args: Vec<String>) -> Result<bool> {
    let (name, input, report) = match args.as_slice() {
        [] => return crate::write_stdout(&usage(program)),
        [name, input] => (name, input, false),
        [name, input, flag] if input == "-" && flag == "--report" => (name, input, true),
        _ => return Err(usage(program)),
    };
    let Some(types) = native::written_types(program, name) else {
        return Err(format!("no function named {name}\n{}", usage(program)));
    };
    let mut vm = Prepared::new(program);
    // Hot numeric functions run as machine code, with the same answers.
    vm.enable_jit();
    let mut call = |input: &str| -> Result<Json> {
        let Json::Array(args) = serde_json::from_str(input).map_err(err)? else {
            return Err("expected a JSON array of arguments".into());
        };
        if args.len() != types.len() {
            return Err(format!("{name} takes {} arguments", types.len()));
        }
        let args = args
            .into_iter()
            .zip(&types)
            .map(|(a, (_, ty))| argument(a, *ty))
            .collect::<Result<Vec<_>>>()?;
        answer(vm.call(name, args).map_err(err)?.0)
    };
    if input != "-" {
        let value = call(input)?;
        return crate::write_stdout(&format!("{value}\n"));
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut good = true;
    for line in std::io::stdin().lock().lines() {
        match call(&line.map_err(err)?) {
            Ok(value) => writeln!(out, "{value}"),
            Err(e) => {
                good = false;
                writeln!(out, "{}", serde_json::json!({"error":e}))
            }
        }
        .map_err(err)?;
    }
    out.flush().map_err(err)?;
    if report {
        eprintln!("{}", vm.jit_report().unwrap_or_default());
    }
    Ok(good)
}

/// A JSON number for a floating parameter becomes that type.
fn argument(value: Json, ty: Option<Type>) -> Result<Value> {
    let precision = match ty {
        Some(Type::Float32) => Some(Precision::Float32),
        Some(Type::Float64) => Some(Precision::Float64),
        _ => None,
    };
    if let Some(precision) = precision
        && let Some(x) = value.as_f64()
    {
        let x = Float::new(precision, x).map_err(|e| e.message)?;
        return Ok(Value::Float(x));
    }
    crate::app::decode(value)
}

fn answer(value: Value) -> Result<Json> {
    Ok(match value {
        Value::Float(x) => x.value().into(),
        Value::List(items) => Json::Array(items.into_iter().map(answer).collect::<Result<_>>()?),
        Value::Record(fields) => Json::Object(
            fields
                .into_iter()
                .map(|(k, v)| Ok((k, answer(v)?)))
                .collect::<Result<_>>()?,
        ),
        other => crate::app::encode(other)?,
    })
}
