mod accelerate;
mod app;
mod binary;
mod branch;
mod bundle;
mod checked;
mod commands;
mod console;
mod contract;
mod data;
mod discover;
mod edit;
mod effects;
mod exchange;
mod executable;
mod generate;
mod host;
mod infer;
mod kv;
mod live;
mod macho;
mod model;
mod modules;
mod native;
mod neural;
mod observe;
mod output;
mod net;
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
mod surface;
mod tools;
mod ui;
use commands::Request;
use ebo_analysis::{Analysis, Database};
use ebo_syntax::Diagnostic;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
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
    if JSON_ERRORS.load(Relaxed) {
        return ebo_modules::Source::new(path, analysis.source())
            .diagnostic(d.clone())
            .to_string();
    }
    let pos = analysis.position(d.range.start()).unwrap();
    format!(
        "{path}:{}:{} [{}] {}",
        pos.line, pos.column, d.code, d.message
    )
}

/// `check --json` and `run --json` report errors as JSON too.
static JSON_ERRORS: AtomicBool = AtomicBool::new(false);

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
    if args.first().is_some_and(|a| a == "--fast-math") {
        args.remove(0);
        ebo_runtime::program::use_fast_math();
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
    if matches!(args.as_slice(), [arg] if arg == "--version" || arg == "-V") {
        return write_stdout(concat!("ebo ", env!("CARGO_PKG_VERSION"), "\n"));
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

/// Keep worker, controller and decoder on the same executable image. Only
/// resolve the installed sibling. Never search the working directory or PATH.
fn remote_command(op: &str, args: &[String]) -> Result<bool, String> {
    if std::env::args().nth(1).as_deref() != Some("app") {
        return Err("app remote uses the limits in the worker and client grants".into());
    }
    let path = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("ebo-remote{}", std::env::consts::EXE_SUFFIX));
    let mut command = std::process::Command::new(path);
    command.arg(op).args(args);
    let explain = |e: io::Error| format!("cannot launch ebo-remote alongside ebo ({e})");
    #[cfg(unix)]
    {
        // Preserve the command's identity, signals and standard streams.
        use std::os::unix::process::CommandExt;
        Err(explain(command.exec()))
    }
    #[cfg(not(unix))]
    {
        command.status().map(|status| status.success()).map_err(explain)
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
        ("", "live") => live::run(&args),
        ("", "edit") => edit::run(args),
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
        ("app", "scope") if args.is_empty() => app::scope(false, None),
        ("app", "scope") if args == ["--session"] => app::scope(true, None),
        ("app", "scope") if args.len() == 3 && args[0] == "--session" && args[1] == "--observe" => {
            app::scope(true, Some(args[2].clone().into()))
        }
        ("app", "scope") => Err(USAGE.into()),
        ("app", "console") => console::run(&args),
        ("app", "terminal" | "surface") => surface::run(op, &args),
        ("app", "subscribe") => system::subscribe(&args),
        ("app", "stream") => system::stream(&args),
        ("app", "actors") => system::actors(&args),
        ("app", "io") => system::io(&args),
        ("app process", _) => system::process(&subcommand(args)),
        ("app session", _) => system::session(op, &args),
        ("app ui", _) => ui::run(op, args),
        ("app cluster", _) => system::cluster(&subcommand(args)),
        ("app remote", _) => remote_command(op, &args),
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
        _ => source(op, &std::mem::take(&mut args)),
    }
}

fn source(command: &str, args: &[String]) -> Result<bool, String> {
    let commands::Options {
        path,
        entry,
        format,
        version,
        json,
        types,
        syntax,
        network,
        self_hosted,
        check,
        select,
        execution,
    } = commands::options(command, args)?;
    if json && matches!(command, "check" | "run") {
        ebo_modules::report_as_json();
        JSON_ERRORS.store(true, Relaxed);
    }
    let target = if matches!(command, "export" | "extract") {
        Some(data::target(
            format.as_deref().unwrap_or("ebo"),
            version.as_deref(),
        )?)
    } else {
        None
    };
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
                && execution.device.is_none()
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
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--surface-decode-stdin")) {
        return surface::decode_stream();
    }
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
