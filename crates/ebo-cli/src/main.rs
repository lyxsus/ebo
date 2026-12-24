mod accelerate;
mod app;
mod batches;
mod binary;
mod branch;
mod bundle;
mod checked;
mod commands;
mod contract;
mod data;
mod discover;
mod effects;
mod exchange;
mod executable;
mod generate;
mod host;
mod infer;
mod learning;
mod macho;
mod model;
mod modules;
mod native;
mod neural;
mod output;
mod packages;
mod plan;
mod profile;
mod project;
mod proof;
mod results;
mod run;
mod save;
mod skill;
mod synthesize;
mod system;
mod tools;
mod ui;
use commands::Request;
use ebo_analysis::{Analysis, Database};
use ebo_syntax::{Diagnostic, Entry};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

/// A command returns this when its arguments fit none of its forms. The
/// entry point replaces it with that command's own usage.
const USAGE: &str = "unexpected arguments";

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

/// Budgets come before the command, since every command shares them.
fn budgets(args: &mut Vec<String>) -> Result<(), String> {
    let mut take = |flag: &str| -> Result<Option<String>, String> {
        if args.first().is_none_or(|a| a != flag) {
            return Ok(None);
        }
        if args.len() < 2 {
            return Err(format!("{flag} needs a value"));
        }
        args.remove(0);
        Ok(Some(args.remove(0)))
    };
    let memory = take("--memory-limit")?;
    ebo_runtime::memory::configure(memory.as_deref())?;
    if let Some(n) = take("--tensor-cells")? {
        let n = n.parse().map_err(|_| "invalid tensor budget")?;
        ebo_runtime::program::set_tensor_cells(n)?;
    }
    if let Some(n) = take("--gradient-cells")? {
        let n = n.parse().map_err(|_| "invalid gradient budget")?;
        ebo_runtime::program::set_gradient_cells(n)?;
    }
    Ok(())
}

fn run() -> Result<bool, String> {
    let mut args: Vec<_> = env::args().skip(1).collect();
    budgets(&mut args)?;
    if let Some(carried) = executable::embedded()? {
        return match carried.function {
            Some(name) => native::serve(&carried.program, &name, args),
            None => executable::serve(&carried.program, args),
        };
    }
    match commands::parse(args)? {
        Request::Help(text) => write_stdout(&text),
        Request::Run(command, args) => {
            let given = args.clone();
            execute(&command, args).map_err(|e| {
                if e == USAGE {
                    commands::mistake(&command, &given)
                } else {
                    e
                }
            })
        }
    }
}

fn execute(path: &str, mut args: Vec<String>) -> Result<bool, String> {
    let (group, op) = path.rsplit_once(' ').unwrap_or(("", path));
    let subcommand = |args: Vec<String>| [vec![op.to_owned()], args].concat();
    match (group, op) {
        ("", "new" | "test" | "repl")
        | ("package", "std")
        | ("inspect", "coverage" | "debug" | "bench") => tools::run(op, args),
        ("", "apply") => app::apply(args),
        ("", "save") => save::run(args),
        ("", "chat") => system::model("chat", &args),
        ("", "doc")
            if args.iter().any(|a| {
                a == "std" || a == "host" || a.starts_with("std::") && !Path::new(a).exists()
            }) =>
        {
            project::library_doc(args)
        }
        ("", "doc") if args.iter().any(|a| a == "--rdf") => project::doc(args),
        ("", "add") | ("package", "fetch") => packages::command(op, args),
        ("", "lsp") if args.is_empty() => {
            ebo_runtime::lang::trees::save_no_more();
            ebo_lsp::stdio().map(|_| true).map_err(|e| e.to_string())
        }
        ("", "lsp") => Err(USAGE.into()),
        ("db", _) => system::db(&subcommand(args)),
        ("data exchange", _) => exchange::run(subcommand(args)),
        ("package", "build" | "invoke") => bundle::run(args, op == "build"),
        ("package", "release") => project::release(args),
        ("package", "publish") => project::publish(args),
        ("app", "serve" | "state" | "transaction") => {
            system::state(&args, op == "serve", op == "transaction")
        }
        ("app", "subscribe") => system::subscribe(&args),
        ("app", "stream") => system::stream(&args),
        ("app", "actors") => system::actors(&args),
        ("app", "io") => system::io(&args),
        ("app process", _) => system::process(&subcommand(args)),
        ("app session", _) => system::session(op, &args),
        ("app ui", _) => ui::run(op, args),
        ("app cluster", _) => system::cluster(&subcommand(args)),
        ("model", "export" | "inspect") => model::run(subcommand(args)),
        ("model", "generate") => system::model("generate", &args),
        ("model", "quantize") => system::model("quantize", &args),
        ("model", "branch") => branch::run(args),
        ("model", "document" | "tokenize" | "investigate") => system::model(op, &args),
        ("model tensor", _) => binary::run(subcommand(args)),
        ("model neural", _) => system::neural(&subcommand(args)),
        ("learn", "discover") => discover::run(args),
        ("learn", "synthesize") => synthesize::run(args),
        ("learn skill", _) => skill::run(subcommand(args)),
        ("proof", "issue" | "verify" | "export" | "lean") => proof::run(subcommand(args)),
        ("proof", "compile") => {
            let [file] = args.as_slice() else {
                return Err(USAGE.into());
            };
            let source = ebo_code::command::read_source(file)?;
            write_stdout(&ebo_runtime::compiler::compile(&source)?)
        }
        ("proof", "verify-code") => {
            if !matches!(args.len(), 2 | 3) || args.get(2).is_some_and(|f| f != "--run") {
                return Err(USAGE.into());
            }
            write_stdout(&format!("{}\n", ebo_code::command::run(&args)?))
        }
        ("proof plan", _) => plan::run(subcommand(args)),
        ("inspect", "effects") => effects::run(args),
        ("inspect", "infer") => infer::run(args),
        ("inspect", "vm") => profile::vm(args),
        ("inspect", "profile") => profile::run(args),
        ("inspect", "limit") => system::limit(&args),
        ("inspect", "maintain") => system::maintain(&args),
        ("device", "compute") => accelerate::compute(args),
        ("device", "accelerate") => accelerate::run(args),
        ("device", "compare") => accelerate::compare(args),
        ("device", "native") => native::run(args),
        ("device", "jit") => native::jit(args),
        ("device", "coverage") => native::coverage(args),
        ("device", "gpu") => native::gpu(args),
        // The rest read one source file.
        _ => source(op, std::mem::take(&mut args).into_iter()),
    }
}

fn source(command: &str, mut args: impl Iterator<Item = String>) -> Result<bool, String> {
    let data_only = matches!(command, "roundtrip" | "export");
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
    let modules = matches!(command, "link" | "doc" | "check" | "run");
    let mut network = false;
    let mut self_hosted = false;
    let mut start = false;
    let mut syntax = false;
    let mut types = false;
    let mut select = None;
    let mut execution = modules::Execution::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--self-hosted" if command == "check" && !self_hosted => self_hosted = true,
            "--syntax" if command == "check" && !syntax => syntax = true,
            "--types" if command == "check" && !types => types = true,
            "--explicit" | "--legacy"
                if modules && execution.profile == ebo_modules::Profile::Auto =>
            {
                execution.profile = if arg == "--explicit" {
                    ebo_modules::Profile::Explicit
                } else {
                    ebo_modules::Profile::Legacy
                }
            }
            "--offline" if modules && !execution.offline => execution.offline = true,
            "--locked" if modules && !execution.locked => execution.locked = true,
            "--json" if modules && !json => json = true,
            "--device" if command == "run" && execution.device.is_none() => {
                execution.device = Some(modules::device(&args.next().ok_or(USAGE)?)?);
            }
            "--reference" if command == "run" && !execution.reference => execution.reference = true,
            "--checked" if command == "run" && !execution.strict => execution.strict = true,
            "--full" if command == "run" && !execution.full => execution.full = true,
            "--model" | "--live-ranker" if command == "run" && execution.model.is_none() => {
                execution.live = arg == "--live-ranker";
                execution.model = Some(args.next().filter(|v| !v.starts_with("--")).ok_or(USAGE)?)
            }
            "--allow-backward" if command == "run" && execution.backward.is_none() => {
                execution.backward =
                    Some(args.next().filter(|v| !v.starts_with("--")).ok_or(USAGE)?)
            }
            "--allow-network" if modules && !network => network = true,
            "--select" if command == "run" && select.is_none() => {
                select = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or(USAGE)?,
                )
            }
            "--check" if matches!(command, "fmt" | "roundtrip") && !check => check = true,
            "--profile" if data_only && profile.is_none() => {
                profile = Some(args.next().ok_or(USAGE)?)
            }
            "--format" if matches!(command, "export" | "extract") && format.is_none() => {
                format = Some(args.next().ok_or(USAGE)?)
            }
            "--rdf-version" if matches!(command, "export" | "extract") && version.is_none() => {
                version = Some(args.next().ok_or(USAGE)?)
            }
            "--start" if matches!(command, "check" | "fmt" | "tree" | "symbols") && !start => {
                start = true;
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
        && profile != ebo_data::DATA_PROFILE
    {
        return Err(format!(
            "unsupported data profile {profile:?}. This build reads {}",
            ebo_data::DATA_PROFILE
        ));
    }
    if network && (execution.offline || execution.locked || command != "run") {
        return Err("only an unlocked online run may use --allow-network. Use ebo package fetch to acquire module bytes".into());
    }
    let target = if matches!(command, "export" | "extract") {
        Some(data::target(
            format.as_deref().unwrap_or("ebo"),
            version.as_deref(),
        )?)
    } else {
        None
    };
    if execution.backward.is_some() && (execution.model.is_none() || execution.live) {
        return Err("--allow-backward requires --model".into());
    }
    let path = path
        .or_else(|| {
            (matches!(
                command,
                "run" | "check" | "fmt" | "doc" | "link" | "symbols"
            ) && Path::new("main.ebo").is_file())
            .then(|| "main.ebo".to_owned())
        })
        .ok_or(USAGE)?;
    // Imports need a place to start from, so only syntax can be checked in
    // text without one.
    syntax |= command == "check" && (path == "-" || entry != Entry::Program);
    if syntax && (json || types) {
        return Err("--json and --types need a whole program in a file".into());
    }
    if modules && !syntax && path == "-" {
        return Err(format!(
            "{command} requires a source file to scope local reads"
        ));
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
    if self_hosted {
        if network {
            return Err("self-hosted analysis is offline".into());
        }
        let tree = ebo_runtime::syntax_graph::Syntax::parse(&source)?;
        let result = ebo_runtime::self_host::typecheck(&tree.into())?;
        if json {
            write_stdout(&format!("{result}\n"))?;
        } else {
            println!(
                "Self-hosted scalar analysis · {}",
                result["result"].as_str().unwrap_or("unresolved")
            );
            for row in result["diagnostics"].as_array().unwrap() {
                println!(
                    "{} bytes {} · {} · {}",
                    path, row["span"], row["status"], row["reason"]
                );
            }
            if let Some(e) = result["evidence"]["proof"].as_array() {
                println!("{} checked proof steps", e.len());
            }
        }
        return Ok(result["ok"] == true);
    }
    if command == "check"
        && !(syntax || json || types || execution.locked)
        && let Some(ok) = checked::again(&path, &source, &execution)
    {
        return Ok(ok);
    }
    let mut db = Database::default();
    if matches!(command, "export" | "extract" | "roundtrip" | "run") {
        db.set_resource((&path).into(), source, packages::resource(&path)?);
    } else {
        db.set_source(&path, source);
    }

    let analysis = db.analyze(Path::new(&path), entry).unwrap();
    let parsed = &analysis.parse;
    let ok = parsed.diagnostics.is_empty();
    let warnings = if command == "check" && !syntax {
        analysis.lints()
    } else {
        &[]
    };
    let mut said = String::new();
    for d in parsed.diagnostics.iter().chain(warnings) {
        said += &diagnostic(&path, analysis, d);
        said.push('\n');
    }
    eprint!("{said}");
    match command {
        "run"
            if ok
                && select.is_none()
                && execution.model.is_none()
                && !execution.locked
                && !execution.offline
                && execution.profile == ebo_modules::Profile::Auto
                && !packages::in_project(&path)
                && modules::single_request(analysis) =>
        {
            return run::execute(&path, analysis, json, execution.strict);
        }
        "check" if ok && !syntax => {
            return modules::check(
                &path,
                analysis,
                json,
                types,
                (warnings.len(), said),
                execution,
            );
        }
        "run" | "link" | "doc" if ok => {
            return modules::execute(
                command,
                &path,
                analysis,
                select.as_deref(),
                json,
                network,
                execution,
            );
        }
        "extract" if ok => return data::extract(&path, analysis, target.unwrap()),
        "roundtrip" | "export" if ok => return data::execute(&path, analysis, target, check),
        "fmt" if ok => {
            let formatted =
                ebo_runtime::lang::format(parsed).map_err(|d| diagnostic(&path, analysis, &d))?;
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
        "check" if ok => println!(
            "{path} · {} syntax is correct",
            format!("{entry:?}").to_lowercase()
        ),
        _ => (),
    }
    Ok(ok)
}

fn main() -> ExitCode {
    ebo_runtime::lang::trees::keep();
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
