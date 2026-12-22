//! Offline host for typed observations. Checkpoints are immutable files.
use crate::{host::Host, write_stdout};
use ebo_modules::Program;
use ebo_runtime::program::session::{Checkpoint, MAX_BYTES, Reply};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

fn read(path: &str) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut bytes = vec![];
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("session file exceeds 64 MiB".into());
    }
    Ok(bytes)
}
fn checkpoint(path: &str) -> Result<Checkpoint, String> {
    let state: Checkpoint = serde_json::from_slice(&read(path)?).map_err(|e| e.to_string())?;
    state.inspect()?;
    Ok(state)
}
fn link(path: &str) -> Result<(Host, Program), String> {
    let text = String::from_utf8(read(path)?).map_err(|e| e.to_string())?;
    let (host, entry) = Host::open(path, &text, false)?;
    let program = Program::link(entry, |from, request| host.import(from, request))
        .map_err(|e| e.to_string())?;
    Ok((host, program))
}

fn emit(state: &Checkpoint, output: Option<&str>) -> Result<bool, String> {
    let mut data = serde_json::to_string(state).map_err(|e| e.to_string())?;
    data.push('\n');
    if data.len() > MAX_BYTES {
        return Err("checkpoint exceeds 64 MiB".into());
    }
    if let Some(path) = output {
        let dir = Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut file = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        file.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist_noclobber(path)
            .map_err(|e| format!("cannot create checkpoint {path}: {e}"))?;
    }
    write_stdout(&data)
}

pub fn run(args: Vec<String>) -> Result<bool, String> {
    match args.as_slice() {
        [cmd, input] if cmd == "inspect" => emit(&checkpoint(input)?, None),
        [cmd, path, input] if cmd == "replay" => {
            let (host, p) = link(path)?;
            let state = checkpoint(input)?;
            state.replay(&p, &mut |from, key| host.graph(from, key))?;
            emit(&state, None)
        }
        [cmd, path, target, id, out] if cmd == "start" => {
            let (host, p) = link(path)?;
            let state = Checkpoint::start(&p, &mut |from, key| host.graph(from, key), target, id)?;
            emit(&state, Some(out))
        }
        [cmd, path, input, reply, out, flag, channel] if cmd == "resume" && flag == "--permit" => {
            let (host, p) = link(path)?;
            let state = checkpoint(input)?;
            let reply: Reply = serde_json::from_slice(&read(reply)?).map_err(|e| e.to_string())?;
            let next = state.resume(&p, &mut |from, key| host.graph(from, key), reply, channel)?;
            emit(&next, Some(out))
        }
        _ => Err(crate::USAGE.into()),
    }
}
