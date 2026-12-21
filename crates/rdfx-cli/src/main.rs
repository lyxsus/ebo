mod data;
mod output;
mod run;
use rdfx_analysis::{Analysis, Database};
use rdfx_syntax::{Diagnostic, Entry};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

const USAGE: &str = "Usage: rdfx <check|tree|symbols|lint> [--start program|dataset|expression] <file|->\n       rdfx fmt [--check] [--start program|dataset|expression] <file|->\n       rdfx run [--json] <file>\n       rdfx roundtrip [--check] [--profile rdfx-data/0.2] <file|->\n       rdfx export [--profile rdfx-data/0.2] [--format rdfx|trig|nquads|turtle|ntriples] [--rdf-version 1.1|1.2] <file|->\n       rdfx lsp";

fn write_stdout(text: &str) -> Result<bool, String> {
    io::stdout()
        .lock()
        .write_all(text.as_bytes())
        .map(|_| true)
        .map_err(|e| e.to_string())
}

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
        "check" | "tree" | "symbols" | "lint" | "fmt" | "run" | "roundtrip" | "export" => (),
        _ => return Err(USAGE.into()),
    }
    let data_only = matches!(command.as_str(), "roundtrip" | "export");
    let mut entry = if data_only {
        Entry::Dataset
    } else {
        Entry::Program
    };
    let mut check = false;
    let mut format = None;
    let mut version = None;
    let mut profile = None;
    let mut path = None;
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" if command == "run" && !json => json = true,
            "--check" if matches!(command.as_str(), "fmt" | "roundtrip") && !check => check = true,
            "--profile" if data_only && profile.is_none() => {
                profile = Some(args.next().ok_or(USAGE)?)
            }
            "--format" if command == "export" && format.is_none() => {
                format = Some(args.next().ok_or(USAGE)?)
            }
            "--rdf-version" if command == "export" && version.is_none() => {
                version = Some(args.next().ok_or(USAGE)?)
            }
            "--start" if !data_only && command != "run" => {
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
    if let Some(profile) = profile
        && profile != rdfx_data::DATA_PROFILE
    {
        return Err(format!(
            "unsupported data profile {profile:?}. This build reads {}",
            rdfx_data::DATA_PROFILE
        ));
    }
    let target = if command == "export" {
        Some(data::target(
            format.as_deref().unwrap_or("rdfx"),
            version.as_deref(),
        )?)
    } else {
        None
    };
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
        "roundtrip" | "export" if ok => return data::execute(&path, analysis, target, check),
        "fmt" if ok => {
            let formatted =
                rdfx_syntax::format(parsed).map_err(|d| diagnostic(&path, analysis, &d))?;
            if !check {
                return write_stdout(&formatted);
            }
            if formatted != analysis.source() {
                eprintln!("{path} would be reformatted");
                return Ok(false);
            }
        }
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
