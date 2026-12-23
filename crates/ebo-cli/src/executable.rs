//! One file that holds the runtime and a bundled program. It is a copy of this
//! executable with the program appended, so building one needs no compiler.
//! The program gets no files, graphs or network.
use crate::app::Result;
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
    fs::File,
    io::{BufRead, Read, Seek, SeekFrom, Write},
    process::{Command, Stdio},
};

/// Ends a packaged executable, after the bundle, its digest and its length.
const MAGIC: &[u8; 8] = b"EBOAPP01";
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
    if payload.len() as u64 > LARGEST {
        return Err("the program is larger than 64 MiB".into());
    }
    let out = std::path::Path::new(out);
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty());
    let mut file = tempfile::NamedTempFile::new_in(parent.unwrap_or(".".as_ref())).map_err(err)?;
    let runtime = std::env::current_exe().map_err(err)?;
    std::io::copy(&mut File::open(&runtime).map_err(err)?, &mut file).map_err(err)?;
    for part in [
        &payload[..],
        content_id(&payload).as_bytes(),
        &(payload.len() as u64).to_le_bytes(),
        MAGIC,
    ] {
        file.write_all(part).map_err(err)?;
    }
    let permissions = std::fs::metadata(&runtime).map_err(err)?.permissions();
    file.as_file().set_permissions(permissions).map_err(err)?;
    // Start it once before publishing. A system can refuse a changed binary.
    let file = file.into_temp_path();
    let started = Command::new(std::path::absolute(&file).map_err(err)?)
        .stdout(Stdio::null())
        .status()
        .map_err(|e| format!("the packaged executable does not start: {e}"))?;
    if !started.success() {
        return Err(format!("the packaged executable does not start: {started}"));
    }
    file.persist_noclobber(out).map_err(err)?;
    println!(
        "{}",
        serde_json::json!({"sources":bundle.units.len(),"sha256":content_id(&payload)})
    );
    Ok(true)
}

/// The program carried by the running executable, if it is a packaged one.
pub(super) fn embedded() -> Result<Option<Program>> {
    let Ok(mut file) = std::env::current_exe().and_then(File::open) else {
        return Ok(None);
    };
    let size = file.metadata().map_err(err)?.len();
    let mut trailer = [0; TRAILER];
    if size < TRAILER as u64 {
        return Ok(None);
    }
    file.seek(SeekFrom::End(-(TRAILER as i64))).map_err(err)?;
    file.read_exact(&mut trailer).map_err(err)?;
    if &trailer[DIGEST + 8..] != MAGIC {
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
    ebo_runtime::artifact::load(&payload[..]).map(Some)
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
