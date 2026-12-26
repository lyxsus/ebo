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
    if let ["lean", file] | ["lean", "--graph", file] = args.as_slice() {
        let src = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let (_, program) = link(file, &src)?;
        write_stdout(&match args.len() {
            2 => match std::env::var_os("EBO_LEAN_INPUT_ROOT") {
                Some(root) => {
                    ebo_runtime::lean::to_lean_with_inputs(&program, std::path::Path::new(&root))?
                }
                None => ebo_runtime::lean::to_lean(&program)?,
            },
            _ => ebo_runtime::lean::graph(&program)?,
        })?;
        return Ok(true);
    }
    // `export` verifies too, and prints what the kernel was asked.
    let mut cases = (args.first() == Some(&"export")).then(String::new);
    let (file, proof, name) = match args.as_slice() {
        ["issue", file] => (*file, None, None),
        ["issue", file, name] => (*file, None, Some(*name)),
        ["verify" | "export", file, proof] => (*file, Some(*proof), None),
        ["verify" | "export", file, proof, name] => (*file, Some(*proof), Some(*name)),
        _ => return Err(crate::USAGE.into()),
    };
    let src = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let wire = proof.map(read).transpose()?;
    let output = run_question(file, &src, name, wire.as_deref(), cases.as_mut());
    if let Some(cases) = cases {
        // A rejected certificate is a useful case as well.
        write_stdout(&cases)?;
        return output.map(|_| true);
    }
    let end = if wire.is_some() { "\n" } else { "" };
    write_stdout(&format!("{}{end}", output?))
}

fn link(file: &str, src: &str) -> Result<(Host, Program), String> {
    let (mut host, mut entry) = Host::open(file, src, false)?;
    host.configure(&mut entry, ebo_modules::Profile::Auto, false)?;
    let program = Program::link(entry, |f, p| host.import(f, p)).map_err(|e| e.to_string())?;
    host.verify_link(&program)?;
    Ok((host, program))
}

fn run_question(
    file: &str,
    src: &str,
    name: Option<&str>,
    wire: Option<&[u8]>,
    cases: Option<&mut String>,
) -> Result<String, String> {
    let output = match name.is_none().then(|| Question::parse(src)) {
        // One request over one Turtle file keeps the original format.
        Some(Ok(q)) => {
            let (host, entry) = Host::open(file, src, false)?;
            let path = host.local_path(&entry.location, q.resource())?;
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            let receipt = match (wire, cases) {
                (Some(wire), Some(cases)) => q.export(&bytes, wire, cases)?,
                (Some(wire), None) => q.verify(&bytes, wire)?,
                (None, _) => return text(q.issue(&bytes)?),
            };
            serde_json::to_string(&receipt).map_err(|e| e.to_string())?
        }
        _ => {
            let (host, program) = link(file, src)?;
            let claim = |host: &Host| -> Result<Claim, String> {
                let mut reader = |from: &str, req: &str| host.graph(from, req);
                Engine::new(&program, &mut reader)
                    .question(name)
                    .map_err(|e| e.to_string())
            };
            let question = claim(&host)?;
            match (wire, cases) {
                (Some(wire), Some(cases)) => question.export(wire, cases)?.to_string(),
                (Some(wire), None) => question.verify(wire)?.to_string(),
                (None, _) => {
                    let mut reader = |from: &str, req: &str| host.graph(from, req);
                    let answer = Engine::new(&program, &mut reader)
                        .answer(name)
                        .map_err(|e| e.to_string())?;
                    text(question.issue(&answer)?)?
                }
            }
        }
    };
    Ok(output)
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
