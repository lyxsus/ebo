//! Offline proof-producing reflection experiment. Replay needs no optimizer.
mod open;
mod replay;
mod resolve;
use ebo_modules::{Program, Source, content_id};
use ebo_runtime::{
    compiler::COMPILER,
    program::{Value, offline_call},
    self_host::TYPES,
};
use std::io::Read;

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

const QUOTATION: &str = include_str!("../../../../../examples/logic/quotation.ebo");
const OPTIMIZER: &str = include_str!("../../../../../examples/logic/optimizer.ebo");
fn read(path: &str, limit: u64) -> Result<String, String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > limit {
        return Err("input too large".into());
    }
    Ok(text)
}
fn produce(name: &str, args: Vec<Value>) -> Result<String, String> {
    let source = if name == "scalar" {
        Source::new("quotation.ebo", QUOTATION)
    } else {
        Source::new("optimizer.ebo", OPTIMIZER)
    };
    let lib = Program::link(source, |_, path| match path {
        "./compiler.ebo" => Ok(Source::new("compiler.ebo", COMPILER)),
        "./types.ebo" => Ok(Source::new("types.ebo", TYPES)),
        _ => Err("no import authority".into()),
    })
    .map_err(|e| e.to_string())?;
    let Value::String(out) = offline_call(&lib, name, args).map_err(|e| e.to_string())? else {
        return Err("missing certificate".into());
    };
    Ok(out.to_string())
}
fn run() -> Result<(), String> {
    ebo_runtime::memory::configure(None)?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, file] if flag == "--quote" => {
            let syntax =
                ebo_runtime::syntax_graph::ResourceSyntax::expression(&read(file, 65536)?)?;
            print!("{}", syntax.reflect().dataset.to_ebo());
            return Ok(());
        }
        [flag, file] if flag == "--run-graph" || flag == "--run-quote" => {
            let data = ebo_data::Dataset::parse(&read(file, 5 << 20)?).map_err(|e| e.message)?;
            if data.named_graphs().len() != 0 || data.triple_count() > 4096 {
                return Err("expected one bounded default graph".into());
            }
            let g = Value::Graph(std::rc::Rc::new(ebo_runtime::view::Data::new(
                "input".into(),
                data,
            )));
            let text = produce(
                if flag == "--run-quote" {
                    "scalar"
                } else {
                    "rebuild"
                },
                vec![g],
            )?;
            let wire = ebo_runtime::compiler::compile(&text)?;
            let checked = ebo_code::verify(&text, wire.as_bytes())?;
            println!(
                "{}",
                serde_json::json!({"reconstructed":text,"receipt":checked.receipt(),"value":checked.execute()?})
            );
            return Ok(());
        }
        [file, l, flag] if flag == "--open-graph" => {
            let text = read(file, 65536)?;
            let rows = resolve::build(&text, l, true)?;
            let Value::Graph(g) = resolve::graph(&text, l, &rows) else {
                unreachable!()
            };
            print!("{}", g.dataset.to_ebo());
            return Ok(());
        }

        [file, l, flag, r] if flag == "--prove" => {
            return open::run(&read(file, 65536)?, l, r, None, false);
        }
        [file, l, flag, r, mode, proof]
            if flag == "--prove" && matches!(mode.as_str(), "--replay" | "--export") =>
        {
            return open::run(&read(file, 65536)?, l, r, Some(proof), mode == "--export");
        }
        _ => {}
    }
    let export = args.len() == 3 && args[2] == "--graph";
    if !(export || args.len() == 2 || args.len() == 4 && args[2] == "--replay") {
        return Err("ebo-reflect --quote|--run-graph|--run-quote FILE or ebo-reflect FILE BINDING [--graph | --open-graph | --replay CERTIFICATE | --prove FUNCTION [--replay CERTIFICATE | --export CERTIFICATE]]".into());
    }
    let src = read(&args[0], 65536)?;
    let target = &args[1];
    let rows = resolve::read(&src, target)?;
    if export {
        let Value::Graph(g) = resolve::graph(&src, target, &rows) else {
            unreachable!()
        };
        print!("{}", g.dataset.to_ebo());
        return Ok(());
    }
    let cert = if args.len() == 4 {
        serde_json::from_str::<replay::Certificate>(&read(&args[3], 5 << 20)?)
            .map_err(|e| e.to_string())?
    } else {
        let out = produce("optimize", vec![resolve::graph(&src, target, &rows)])?;
        replay::Certificate {
            source: content_id(src.as_bytes()),
            selected: target.clone(),
            proof: serde_json::from_str(&out).map_err(|e| e.to_string())?,
        }
    };
    if args.len() == 4 {
        println!("{}", replay::check(&src, target, &rows, &cert)?);
    } else {
        replay::check(&src, target, &rows, &cert)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&cert).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
