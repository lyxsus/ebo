mod accelerate;
mod actors;
mod app;
mod application;
mod batches;
mod binary;
mod branch;
mod bundle;
mod cluster;
mod contract;
mod data;
mod db;
mod discover;
mod effects;
mod exchange;
mod flow;
mod generate;
mod host;
mod infer;
mod learning;
mod maintain;
mod model;
mod modules;
mod native;
mod neural;
mod output;
mod packages;
mod plan;
mod process;
mod profile;
mod project;
mod proof;
mod provider;
mod results;
mod run;
mod save;
mod session;
mod skill;
mod sparql;
mod state;
mod store;
mod synthesize;
mod tools;
mod ui;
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

const USAGE: &str = "Usage: ebo [--memory-limit SIZE|none] COMMAND ...\n       ebo synthesize FILE DEVICE [--learn BOUND] [JSON_ACTION_IRIS|--rdf]\n       ebo discover FILE DEVICE [--edits | --rounds N | --policy N]\n       ebo process branch FILE LOG REV DEST | process resident FILE LOG | process fulfill FILE LOG BASE --grant KIND KEY TARGET | process start FILE LOG JSON | process schedule FILE ROUNDS LOG... | process inspect FILE LOG | process reply FILE LOG BASE KEY JSON | process cancel FILE LOG BASE\n       ebo io FILE JSON [--grant KIND KEY TARGET ...] [--record LOG | --replay LOG]\n       ebo sparql import DB BASE RDF | sparql update DB BASE FILE | sparql translate FILE | sparql query DB REV FILE [SERVICE_URL ...] | sparql client URL FILE | sparql serve DB REV PORT [--updates TOKEN_FILE]\n       ebo native FILE DEST\n       ebo actors FILE HANDLER WORKERS BATCH\n       ebo dataset read|write DB REV FILE FUNCTION JSON | dataset slice|decide DB REV AXIS TERM FILE FUNCTION JSON\n       ebo dataset watch DB START END FILE FUNCTION WORKERS | dataset follow DB START LIMIT IDLE_MS FILE FUNCTION JSON_STATE\n       ebo dataset replay DB START END FILE FUNCTION | dataset session DB FILE checked|vm | dataset serve DB FILE PORT ACCESS_FILE\n       ebo compute FILE FUNCTION JSON_ARGS|- DEVICE\n       ebo db commit FILE BASE DATA | db show FILE REV | db find FILE AXIS TERM [REV] | db patch FILE BASE DELETE INSERT | db restore FILE BASE REV\n       ebo build FILE OUTPUT | invoke BUNDLE FUNCTION JSON_ARRAY\n       ebo doc FILE [--rdf] | release DIR OUTPUT | publish DIR REGISTRY | coverage FILE | debug FILE FUNCTION JSON_ARRAY | new DIR | std DIR | test [FILE] | repl | bench FILE FUNCTION JSON_ARRAY COUNT\n       ebo limit MS FILE FUNCTION JSON_ARRAY | apply FILE FUNCTION JSON_ARRAY|@FILE [--steps N] | stream FILE FUNCTION JOBS [--replies FILE] [--handlers FILE] [--history record|replay] [--contract FILE] [--read KEY=FILE] [--timeout-ms N] [--cancel-file FILE] | maintain FILE NAME [--verify] | infer FILE NAME | effects FILE ENTRY [--prove-reader]\n       ebo accelerate FILE FUNCTION --device auto|cpu|metal|cuda|tpu|xla-cpu|webgpu [--stablehlo OUTPUT]\n       ebo vm FILE FUNCTION JSON_ARRAY [--trace] | profile FILE FUNCTION JSON_ROWS | state FILE DIR [JSON] | transaction FILE DIR [JSON] | subscribe DIR FROM [--follow] | serve FILE DIR PORT [--users FILE]\n       ebo document FILE | tokenize MODEL TEXT [--chat] | investigate POLICY MODEL FILE QUESTION [--metal] | session [--locked] [--offline] start PROGRAM TARGET SESSION OUT | session inspect IN\n       ebo session [--locked] [--offline] resume PROGRAM IN REPLY OUT --permit CHANNEL | session replay PROGRAM IN\n       ebo session [--locked] [--offline] serve PROGRAM TARGET [--permit CHANNEL ...] [--capacity N] [--model-cache-mib N] [--device cpu|auto|metal]\n       ebo model <export|inspect> [--locked] [--offline] PROGRAM BINDING\n       ebo quantize INPUT.safetensors OUTPUT.safetensors\n       ebo generate PROGRAM CHECKPOINT (JSON_IDS | --prompt TEXT) --steps N [--device cpu|metal] [--kv-cache [--prefill-chunk N]] [--plan] [--no-fusion] [--temperature T] [--top-k K] [--top-p P] [--seed S] [--logits FILE | --trace FILE]\n       ebo chat CHECKPOINT [--program FILE] [--device cpu|metal] [--system TEXT] [--think] [--max-tokens N] [--context N] [--temperature T] [--top-k K] [--top-p P] [--seed S] [--stats]\n       ebo <check|tree|symbols|lint> [--start program|dataset|expression] <file|->\n       ebo fmt [--check] [--start program|dataset|expression] <file|->\n       ebo add ALIAS [--source SOURCE] [--version RANGE] [--revision REF]\n       ebo fetch [--update] [--registry DIR] [--allow-network] [--locked] [--offline] FILE\n       ebo extract [--format ebo|trig|nquads|turtle|ntriples] [--rdf-version 1.1|1.2] FILE\n       ebo run [--reference] [--explicit|--legacy] [--locked] [--offline] [--json] [--checked] [--device cpu|auto|metal] [--select name] [--model MODEL [--allow-backward ROUTE] | --live-ranker MODEL] [--allow-network] <file>\n       ebo save PROGRAM NAME OUTPUT.trig\n       ebo tensor export PROGRAM OUTPUT NAME ... | tensor inspect FILE | tensor inline FILE NAME | tensor roundtrip FILE OUTPUT\n       ebo skill pack SPEC OUTPUT | skill inspect FILE | skill verify FILE [--expect SHA256] | skill unpack FILE DIR\n       ebo skill witness SOURCE | skill contract BANK [PROBES] | skill run FILE --expect SHA256 --bank BANK --input INPUT [--plan PLAN]\n       ebo skill discover FILE --expect SHA256 --bank BANK [--uses N] [--bytes N] [--output PLAN]\n       ebo skill verify-plan FILE --expect SHA256 --bank BANK --plan PLAN\n       ebo compile FILE\n       ebo verify SOURCE ARTIFACT|- [--run]\n       ebo typecheck --self-hosted [--json] FILE\n       ebo <link|doc|typecheck> [--explicit|--legacy] [--locked] [--offline] [--json] <file>\n       ebo roundtrip [--check] [--profile ebo-data/0.2] <file|->\n       ebo export [--profile ebo-data/0.2] [--format ebo|trig|nquads|turtle|ntriples] [--rdf-version 1.1|1.2] <file|->\n       ebo exchange compare PIN TRANSCRIPT PROGRAM\n       ebo exchange <inspect|roundtrip|emit name|invoke [integer ...]> <file>\n       ebo store init DIR FILE | store head DIR | store show DIR [REVISION]\n       ebo store apply DIR BASE NAME [--graph IRI] [--remove FILE] [--add FILE]\n       ebo store watch DIR PROGRAM PATTERN [--graph IRI] [--infer PROFILE] [--by COLUMN] [--complete IRI ...] [--shapes FILE] [--verify]\n       ebo neural propose MODEL FRAME SUBJECT PREDICATE OBJECT [--json]\n       ebo neural accept DIR MODEL FRAME SUBJECT PREDICATE OBJECT --approve ID\n       ebo neural attention POOL\n       ebo neural pack FRAME [--compact] | neural inspect | neural serve MODEL [--compact] [--allow-backward ROUTE]\n       ebo neural <run|exchange> MODEL FRAME [--compact] [--allow-backward ROUTE --incoming GRADIENTS]\n       ebo cluster <run|resume> FILE DEPLOYMENT VIEW GRANT DIR [--reverse] [--drop SITE] [--pause-after N] [--verify]\n       ebo cluster audit FILE DEPLOYMENT | cluster worker\n       ebo proof issue SOURCE | ebo proof verify SOURCE CERTIFICATE|-\n       ebo plan audit FILE PLAN VIEW | plan replay FILE PLAN VIEW SCRIPT [--readable MASK] [--allow-reference]\n       ebo ui play [--locked] [--offline] FILE HISTORY [--permit ID ...]\n       ebo ui [--html] replay [--locked] [--offline] FILE HISTORY [--model MODEL | --live-ranker MODEL [--device cpu|auto|metal]] [KEY_IRI ...]\n       ebo ui [--html] inspect FILE [GRAPH_IRI ...]\n       ebo ui [--html] trace DATA PROGRAM POLICY SCRIPT [--permit ID ...] [--live-ranker MODEL --features PATTERN]\n       ebo lsp";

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
    let mut args = env::args().skip(1).collect::<Vec<_>>().into_iter();
    let mut command = args.next().ok_or(USAGE)?;
    if command == "--memory-limit" {
        ebo_runtime::memory::configure(Some(&args.next().ok_or(USAGE)?))?;
        command = args.next().ok_or(USAGE)?;
    } else {
        ebo_runtime::memory::configure(None)?;
    }
    if command == "--tensor-cells" {
        let n = args
            .next()
            .ok_or(USAGE)?
            .parse()
            .map_err(|_| "invalid tensor budget")?;
        command = args.next().ok_or(USAGE)?;
        if command != "run" && command != "branch" {
            return Err("--tensor-cells supports run and branch".into());
        }
        ebo_runtime::program::set_tensor_cells(n)?;
    }
    match command.as_str() {
        "compute" => return accelerate::compute(args.collect()),
        "native" => return native::run(args.collect()),
        "actors" => return actors::run(args.collect()),
        "dataset" => return application::run(args.collect()),
        "db" => return db::run(args.collect()),
        "sparql" => return sparql::run(args.collect()),
        "io" => return provider::run(args.collect()),
        "process" => return process::run(args.collect()),
        "discover" => return discover::run(args.collect()),
        "synthesize" => return synthesize::run(args.collect()),
        "stream" => return flow::run(args.collect()),
        "vm" => return profile::vm(args.collect()),
        "profile" => return profile::run(args.collect()),
        "subscribe" => return state::subscribe(args.collect()),
        "state" | "serve" | "transaction" => {
            return state::run(args.collect(), command == "serve", command == "transaction");
        }
        "coverage" | "debug" | "std" | "new" | "bench" | "test" | "repl" => {
            return tools::run(&command, args.collect());
        }
        "build" | "invoke" => return bundle::run(args.collect(), command == "build"),
        "maintain" => return maintain::run(args.collect()),
        "infer" => return infer::run(args.collect()),
        "effects" => return effects::run(args.collect()),
        "compare" => return accelerate::compare(args.collect()),
        "accelerate" => return accelerate::run(args.collect()),
        "doc" if args.clone().any(|s| s == "--rdf") => return project::doc(args.collect()),
        "publish" => return project::publish(args.collect()),
        "release" => return project::release(args.collect()),
        "limit" => return flow::limit(args.collect()),
        "apply" => return app::apply(args.collect()),
        "lsp" if args.next().is_none() => {
            return ebo_lsp::stdio().map(|_| true).map_err(|e| e.to_string());
        }
        "session" => return session::run(args.collect()),
        "add" | "fetch" => return packages::command(&command, args.collect()),
        "model" => return model::run(args.collect()),
        "save" => return save::run(args.collect()),
        "quantize" => return generate::quantize(args.collect()),
        "branch" => return branch::run(args.collect()),
        cmd @ ("document" | "tokenize" | "investigate") => {
            return generate::investigate::run(cmd, args.collect());
        }
        "generate" => return generate::run(args.collect()),
        "chat" => return generate::chat::run(args.collect()),
        "skill" => return skill::run(args.collect()),
        "tensor" => return binary::run(args.collect()),
        "cluster" => return cluster::run(args.collect()),
        "proof" => return proof::run(args.collect()),
        "compile" => {
            let file = args.next().ok_or(USAGE)?;
            if args.next().is_some() {
                return Err(USAGE.into());
            }
            let source = ebo_code::command::read_source(&file)?;
            let wire = ebo_runtime::compiler::compile(&source)?;
            return write_stdout(&wire);
        }
        "verify" => {
            let receipt = ebo_code::command::run(&args.collect::<Vec<_>>())?;
            return write_stdout(&format!("{receipt}\n"));
        }
        "plan" => return plan::run(args.collect()),
        "neural" => return neural::run(args.collect()),
        "exchange" => return exchange::run(args.collect()),
        "store" => return store::run(args.collect()),
        "ui" => return ui::run(args.collect()),
        "--help" | "-h" => {
            println!("{USAGE}");
            return Ok(true);
        }
        "check" | "tree" | "symbols" | "lint" | "fmt" | "run" | "link" | "doc" | "typecheck"
        | "roundtrip" | "export" | "extract" => (),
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
    let modules = matches!(command.as_str(), "link" | "doc" | "typecheck" | "run");
    let mut network = false;
    let mut self_hosted = false;
    let mut select = None;
    let mut execution = modules::Execution::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--self-hosted" if command == "typecheck" && !self_hosted => self_hosted = true,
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
            "--check" if matches!(command.as_str(), "fmt" | "roundtrip") && !check => check = true,
            "--profile" if data_only && profile.is_none() => {
                profile = Some(args.next().ok_or(USAGE)?)
            }
            "--format" if matches!(command.as_str(), "export" | "extract") && format.is_none() => {
                format = Some(args.next().ok_or(USAGE)?)
            }
            "--rdf-version"
                if matches!(command.as_str(), "export" | "extract") && version.is_none() =>
            {
                version = Some(args.next().ok_or(USAGE)?)
            }
            "--start" if !data_only && !modules => {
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
        return Err("only an unlocked online run may use --allow-network. Use ebo fetch to acquire module bytes".into());
    }
    let target = if matches!(command.as_str(), "export" | "extract") {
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
                command.as_str(),
                "run" | "check" | "fmt" | "lint" | "doc" | "typecheck" | "link" | "symbols"
            ) && Path::new("main.ebo").is_file())
            .then(|| "main.ebo".to_owned())
        })
        .ok_or(USAGE)?;
    if modules && path == "-" {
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
    let mut db = Database::default();
    if matches!(command.as_str(), "export" | "extract" | "roundtrip" | "run") {
        db.set_resource((&path).into(), source, packages::resource(&path)?);
    } else {
        db.set_source(&path, source);
    }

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
        "run" | "link" | "doc" | "typecheck" if ok => {
            return modules::execute(
                &command,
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
                ebo_syntax::format(parsed).map_err(|d| diagnostic(&path, analysis, &d))?;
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
