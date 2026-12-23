use crate::{host::Host, write_stdout};
use ebo_modules::Program;
use ebo_runtime::{
    logic::replay::Question as Claim,
    program::Engine,
    proof::{MAX_BYTES, Question},
};
use std::{
    fs,
    io::{self, Read},
};

pub fn run(args: Vec<String>) -> Result<bool, String> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (file, proof, name) = match args.as_slice() {
        ["issue", file] => (*file, None, None),
        ["issue", file, name] => (*file, None, Some(*name)),
        ["verify", file, proof] => (*file, Some(*proof), None),
        ["verify", file, proof, name] => (*file, Some(*proof), Some(*name)),
        _ => return Err(crate::USAGE.into()),
    };
    let src = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let wire = proof.map(read).transpose()?;
    let output = match name.is_none().then(|| Question::parse(&src)) {
        // One request over one Turtle file keeps the original format.
        Some(Ok(q)) => {
            let (host, entry) = Host::open(file, &src, false)?;
            let path = host.local_path(&entry.location, q.resource())?;
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            match &wire {
                Some(wire) => {
                    serde_json::to_string(&q.verify(&bytes, wire)?).map_err(|e| e.to_string())?
                }
                None => text(q.issue(&bytes)?)?,
            }
        }
        _ => {
            let (mut host, mut entry) = Host::open(file, &src, false)?;
            host.configure(&mut entry, ebo_modules::Profile::Auto, false)?;
            let program =
                Program::link(entry, |f, p| host.import(f, p)).map_err(|e| e.to_string())?;
            host.verify_link(&program)?;
            let claim = |host: &Host| -> Result<Claim, String> {
                let mut reader = |from: &str, req: &str| host.graph(from, req);
                Engine::new(&program, &mut reader)
                    .question(name)
                    .map_err(|e| e.to_string())
            };
            let question = claim(&host)?;
            match &wire {
                Some(wire) => question.verify(wire)?.to_string(),
                None => {
                    let mut reader = |from: &str, req: &str| host.graph(from, req);
                    let answer = Engine::new(&program, &mut reader)
                        .answer(name)
                        .map_err(|e| e.to_string())?;
                    text(question.issue(&answer)?)?
                }
            }
        }
    };
    let end = if wire.is_some() { "\n" } else { "" };
    write_stdout(&format!("{output}{end}"))
}

fn text(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn read(cert: &str) -> Result<Vec<u8>, String> {
    let reader: Box<dyn Read> = if cert == "-" {
        Box::new(io::stdin())
    } else {
        Box::new(fs::File::open(cert).map_err(|e| format!("{cert}: {e}"))?)
    };
    let mut wire = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut wire)
        .map_err(|e| e.to_string())?;
    Ok(wire)
}
