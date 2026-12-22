//! Write one named result with its source facts and proofs to a TriG file.
use crate::{app, data, host::Host};
use ebo_data::{Format, RdfVersion};
use ebo_modules::Program;
use ebo_runtime::{archive::Archive, program::Engine};
use std::{fs, io::Write, path::Path};

pub fn run(args: Vec<String>) -> app::Result<bool> {
    let [path, name, output] = args.as_slice() else {
        return Err("expected save PROGRAM NAME OUTPUT.trig".into());
    };
    if Path::new(output).extension().is_none_or(|e| e != "trig") {
        return Err("save writes TriG. Use an output name that ends in .trig".into());
    }
    let exists = || format!("{output} already exists. Choose a new file");
    if fs::symlink_metadata(output).is_ok() {
        return Err(exists());
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let (mut host, mut source) = Host::open(path, &text, false)?;
    host.configure(&mut source, ebo_modules::Profile::Auto, false)?;
    let program = Program::link(source, |f, p| host.import(f, p)).map_err(|e| e.to_string())?;
    host.verify_link(&program)?;
    let mut reader = |from: &str, req: &str| host.graph(from, req);
    // An unmet promise or an open exclusion must not be stored as a proof.
    let report = Engine::new(&program, &mut reader)
        .run_checked(Some(name))
        .map_err(|e| e.to_string())?;
    let (_, value) = report.values.first().ok_or("missing result")?;
    let archive = Archive::new(value)
        .map_err(|e| format!("cannot save {name}. {e}"))?
        .relative_to(&host.root_prefix());
    let text = archive
        .dataset
        .export(Format::TriG(RdfVersion::V12))
        .map_err(|e| e.to_string())?;
    data::warn_file(&text);
    if archive.sources > 1 {
        eprintln!(
            "the facts of {} source datasets were combined in this file",
            archive.sources
        );
    }

    // The text is complete before the file exists. Never replace a file.
    let mut file = fs::File::create_new(output).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => exists(),
        _ => format!("{output}: {e}"),
    })?;
    if let Err(e) = file
        .write_all(text.as_bytes())
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(output);
        return Err(format!("{output}: {e}"));
    }
    let count = |name| archive.dataset.graph(name).map_or(0, |g| g.triples().len());
    let (conclusions, proofs) = (count(&archive.conclusions), count(&archive.proofs));
    println!(
        "{output} · source triples {} · conclusions {conclusions} in {} · proof triples {proofs} in {}",
        archive.dataset.triple_count() - conclusions - proofs,
        archive.conclusions,
        archive.proofs,
    );
    Ok(true)
}
