use crate::{host::Host, write_stdout};
use rdfx_runtime::proof::{MAX_BYTES, Question};
use std::{
    fs,
    io::{self, Read},
};

pub fn run(args: Vec<String>) -> Result<bool, String> {
    let (file, proof) = match args.as_slice() {
        [cmd, file] if cmd == "issue" => (file, None),
        [cmd, file, proof] if cmd == "verify" => (file, Some(proof)),
        _ => {
            return Err(
                "usage: rdfx proof issue SOURCE | rdfx proof verify SOURCE CERTIFICATE|-".into(),
            );
        }
    };
    let src = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let (host, entry) = Host::open(file, &src, false)?;
    let q = Question::parse(&src)?;
    let path = host.local_path(&entry.location, q.resource())?;
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    if let Some(cert) = proof {
        let reader: Box<dyn Read> = if cert == "-" {
            Box::new(io::stdin())
        } else {
            Box::new(fs::File::open(cert).map_err(|e| e.to_string())?)
        };
        let mut wire = Vec::new();
        reader
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut wire)
            .map_err(|e| e.to_string())?;
        let receipt = q.verify(&bytes, &wire)?;
        write_stdout(&format!(
            "{}\n",
            serde_json::to_string(&receipt).map_err(|e| e.to_string())?
        ))
    } else {
        let wire = q.issue(&bytes)?;
        write_stdout(std::str::from_utf8(&wire).map_err(|e| e.to_string())?)
    }
}
