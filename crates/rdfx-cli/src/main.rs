mod output;
mod run;
use rdfx_analysis::{Analysis, Database};
use rdfx_syntax::{Diagnostic, Entry};
use std::{
    env, fs,
    io::{self, Read},
    path::Path,
    process::ExitCode,
};

const USAGE: &str = "Usage: rdfx <check|tree|symbols|lint> [--start program|dataset|expression] <file|->\n       rdfx run [--json] <file>\n       rdfx lsp";

fn diagnostic(path: &str, analysis: &Analysis, d: &Diagnostic) -> String {
    let pos = analysis.position(d.range.start()).unwrap();
    format!(
        "{path}:{}:{} [{}] {}",
        pos.line, pos.column, d.code, d.message
    )
}

fn run() -> Result<bool, String> {
    let mut args = env::args().skip(1);
    let command = args.next().ok_or(USAGE)?;
    match command.as_str() {
        "lsp" if args.next().is_none() => {
            return rdfx_lsp::stdio().map(|_| true).map_err(|e| e.to_string());
        }
        "--help" | "-h" => {
            println!("{USAGE}");
            return Ok(true);
        }
        "check" | "tree" | "symbols" | "lint" | "run" => (),
        _ => return Err(USAGE.into()),
    }
    let mut entry = Entry::Program;
    let mut path = None;
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" if command == "run" && !json => json = true,
            "--start" if command != "run" => {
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
    if command == "run" && path == "-" {
        return Err("run requires a source file to scope local reads".into());
    }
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
    for d in parsed.diagnostics.iter().chain(warnings) {
        eprintln!("{}", diagnostic(&path, analysis, d));
    }
    match command.as_str() {
        "run" if ok => return run::execute(&path, analysis, json),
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
