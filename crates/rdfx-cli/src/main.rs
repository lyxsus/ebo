use rdfx_analysis::Database;
use rdfx_syntax::Entry;
use std::{
    env, fs,
    io::{self, Read},
    path::Path,
    process::ExitCode,
};

const USAGE: &str =
    "Usage: rdfx <check|tree|symbols|lint> [--start program|dataset|expression] <file|->";

fn run() -> Result<bool, String> {
    let mut args = env::args().skip(1);
    let command = args.next().ok_or(USAGE)?;
    match command.as_str() {
        "--help" | "-h" => {
            println!("{USAGE}");
            return Ok(true);
        }
        "check" | "tree" | "symbols" | "lint" => (),
        _ => return Err(USAGE.into()),
    }
    let mut entry = Entry::Program;
    let mut path = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--start" => {
                entry = match args.next().as_deref() {
                    Some("program") => Entry::Program,
                    Some("dataset") => Entry::Dataset,
                    Some("expression") => Entry::Expression,
                    _ => return Err(USAGE.into()),
                }
            }
            _ if path.is_none() && !arg.starts_with("--") => path = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }
    let path = path.ok_or(USAGE)?;
    let source = if path == "-" {
        let mut text = String::new();
        io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        text
    } else {
        fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?
    };
    let mut db = Database::default();
    db.set_source(&path, source);
    let analysis = db.analyze(Path::new(&path), entry).unwrap();
    let parsed = &analysis.parse;
    let ok = parsed.diagnostics.is_empty();
    let warnings = if command == "lint" {
        analysis.lints()
    } else {
        &[]
    };
    for diagnostic in parsed.diagnostics.iter().chain(warnings) {
        let pos = analysis.position(diagnostic.range.start()).unwrap();
        let (line, col) = (pos.line, pos.column);
        eprintln!(
            "{path}:{line}:{col} [{}] {}",
            diagnostic.code, diagnostic.message
        )
    }
    match command.as_str() {
        "tree" => println!("{:#?}", parsed.root()),
        "symbols" => {
            for symbol in analysis.definitions() {
                let pos = analysis.position(symbol.range.start()).unwrap();
                let (line, col) = (pos.line, pos.column);
                println!("{path}:{line}:{col} {}", symbol.name)
            }
        }
        "check" if ok => println!("{path} parses as {entry:?}"),
        _ => (),
    }
    Ok(ok)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
