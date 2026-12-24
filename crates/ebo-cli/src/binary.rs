use crate::host::Host;
use ebo_binary::{Archive, Bytes};
use ebo_modules::Program;
use ebo_runtime::program::{Engine, Value};
use serde_json::json;
use std::{collections::BTreeMap, fs, io::Write, path::Path};
use tempfile::NamedTempFile;

/// Publish only complete files and never replace an existing destination.
pub(crate) fn save(path: &str, bytes: &[u8]) -> Result<(), String> {
    let dest = Path::new(path);
    let dir = dest
        .parent()
        .filter(|v| !v.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.persist_noclobber(dest)
        .map_err(|e| format!("cannot create {path}: {e}"))?;
    Ok(())
}

fn open(path: &str) -> Result<Archive, String> {
    Archive::decode(Bytes::snapshot(Path::new(path))?)
}

pub fn run(args: Vec<String>) -> Result<bool, String> {
    match args.as_slice() {
        [op, file] if op == "inspect" => {
            let a = open(file)?;
            let previews = a
                .tensors()
                .iter()
                .map(|(name, t)| (name, t.preview(16)))
                .collect::<BTreeMap<_, _>>();
            println!(
                "{}",
                json!({"format":"safetensors","bytes":a.raw().len(),"mapped":a.raw().mapped(),"metadata":a.metadata(),"tensors":previews})
            );
        }
        [op, file, output] if op == "roundtrip" => {
            let a = open(file)?;
            save(output, a.raw().as_slice())?;
        }
        [op, file, key] if op == "inline" => {
            if !ebo_syntax::is_name(key) {
                return Err("inline export needs a bare identifier".into());
            }
            let a = open(file)?;
            let t = a.tensors().get(key).ok_or("missing tensor")?;
            if t.shape().is_empty() {
                println!(
                    r#"{key} = tensor("{}", [], base64"{}")."#,
                    t.dtype(),
                    t.bytes().base64()
                );
            } else {
                println!(
                    r#"{key}: {}{:?} = base64"{}"."#,
                    t.dtype(),
                    t.shape(),
                    t.bytes().base64()
                );
            }
        }
        [op, file, dest, names @ ..] if op == "export" && !names.is_empty() => {
            let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
            let (host, entry) = Host::open(file, &text, false)?;
            let program = Program::link(entry, |from, req| host.import(from, req))
                .map_err(|e| e.to_string())?;
            let mut reader = |from: &str, req: &str| host.graph(from, req);
            let mut engine = Engine::new(&program, &mut reader);
            let mut tensors = BTreeMap::new();
            for name in names {
                let mut r = engine.run_checked(Some(name)).map_err(|e| e.to_string())?;
                let Value::Dense(t) = r.values.pop().unwrap().1 else {
                    return Err(format!("{name} is not a dense tensor"));
                };
                if tensors.insert(name.clone(), *t).is_some() {
                    return Err(format!("duplicate export {name}"));
                }
            }
            let bytes = Archive::encode(&tensors, BTreeMap::new())?;
            save(dest, bytes.as_slice())?;
        }
        _ => return Err(crate::USAGE.into()),
    }
    Ok(true)
}
