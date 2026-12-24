mod decoder;
mod gpu;
mod skill;
use serde_json::{Value, json};
use std::io::{self, Read};

fn query(source: &str, turtle: &str) -> Result<Value, String> {
    let parsed = ebo_syntax::parse(source, ebo_syntax::Entry::Program);
    let req = ebo_core::prepare(&parsed).map_err(|e| e.message)?;
    let data = ebo_runtime::observe(&req, |path| {
        if path == "./review.ttl" {
            Ok(turtle.as_bytes().to_vec())
        } else {
            Err(io::Error::other("Only ./review.ttl is available"))
        }
    })
    .map_err(|e| e.message)?;
    let names = |row: &[ebo_core::Iri]| {
        row.iter()
            .map(|n| n.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let evidence=data.explain(req.selected()).into_iter().map(|w|json!({
 "verified":data.verify(req.selected(),&w),
 "bindings":req.pattern().variables().iter().zip(names(&w.values)).collect::<std::collections::BTreeMap<_,_>>(),
 "paths":w.paths.iter().map(|p|p.iter().map(|&id|data.occurrence(id).map(|row|row.map(|x|x.as_str()))).collect::<Vec<_>>()).collect::<Vec<_>>()
 })).collect::<Vec<_>>();
    Ok(
        json!({"keys":data.keys().iter().take(100).map(|r|names(r)).collect::<Vec<_>>(),"pairs":data.keys().len(),"witnesses":data.witness_count(),"selected":names(req.selected()),"evidence":evidence}),
    )
}

// Publish the linker's export graph verbatim. Preserve aliases and the separate
// host root so the reference and completion engine use the same identities.
fn standard_library() -> Result<Value, String> {
    use ebo_modules::standard::{Native, REVISION, members};
    let mut remaining = vec!["std".to_owned(), "host".to_owned()];
    let mut scopes = serde_json::Map::new();
    while let Some(scope) = remaining.pop() {
        if scopes.contains_key(&scope) {
            continue;
        }
        let mut bindings = serde_json::Map::new();
        for (key, item) in members(&scope).ok_or_else(|| format!("Unknown scope {scope}"))? {
            let target = match item {
                Native::Declaration(name) => json!({"name": name}),
                Native::Namespace(ns) => {
                    remaining.push(ns.to_string());
                    json!({"scope": ns})
                }
            };
            bindings.insert(key.clone(), target);
        }
        scopes.insert(scope, Value::Object(bindings));
    }
    Ok(json!({"revision": REVISION, "scopes": scopes}))
}

fn run(input: &str) -> Result<Value, String> {
    let args: Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let source = args["source"].as_str().ok_or("missing program")?;
    match args["mode"].as_str() {
        Some("standard") => return standard_library(),
        Some("session" | "program" | "checked" | "types") => return program(&args, source),
        Some("gpu") => return gpu::run(&args, source),
        Some("skill") => return skill::run(source),
        Some("attention") => {
            let pool: ebo_runtime::neural::attention::Pool =
                serde_json::from_str(source).map_err(|e| e.to_string())?;
            let r = pool.evaluate().map_err(|e| e.to_string())?;
            return Ok(
                json!({"summary":"Merged attention","output":serde_json::to_string_pretty(&r).map_err(|e|e.to_string())?}),
            );
        }
        Some("dataset") => return dataset(source),
        Some("syntax") => {
            let parsed = ebo_syntax::parse(source, ebo_syntax::Entry::Program);
            if let Some(d) = parsed.diagnostics.first() {
                return Err(d.message.clone());
            }
            return Ok(
                json!({"summary":"Syntax accepted","output":format!("{:#?}",parsed.root())}),
            );
        }
        _ => (),
    }
    if let Some(ttl) = args["data"].as_str() {
        return query(source, ttl);
    }
    let wire = ebo_runtime::compiler::compile(source)?;
    let verified = ebo_code::verify(source, wire.as_bytes())?;
    let mut report = verified.receipt();
    report["value"] = verified.execute()?;
    report["artifact"] = serde_json::from_str(&wire).map_err(|e| e.to_string())?;
    Ok(report)
}
fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    println!("{}", run(&input).unwrap_or_else(|e| json!({"error":e})));
}

#[path = ".wasm/results/mod.rs"]
mod results;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    interactive::LiveRanker,
    neural::{
        Grant, Model,
        device::{Device, Runner},
    },
    program::Engine,
};
use std::cell::RefCell;
thread_local! {static BUFFER:RefCell<String>=const{RefCell::new(String::new())};}
fn write_stdout(text: &str) -> Result<bool, String> {
    if text.len() > 4 * 1024 * 1024 {
        return Err("Output exceeds 4 MiB. Select a binding.".into());
    }
    BUFFER.with(|b| b.replace(text.into()));
    Ok(true)
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn dataset(source: &str) -> Result<Value, String> {
    use ebo_data::{Dataset, Format, RdfVersion};
    let data = Dataset::parse(source).map_err(|d| format!("{} {}", d.code, d.message))?;
    let export = data
        .export(Format::TriG(RdfVersion::V12))
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "summary": count(data.triple_count(), "triple"),
        "detail": format!("{} · {}", count(data.named_graphs().len(), "named graph"), count(data.blank_count(), "blank node")),
        "output": export,
        "json": data.to_ebo()
    }))
}

mod project;

fn program(args: &Value, source: &str) -> Result<Value, String> {
    let files = &args["files"];
    let entry = args["path"].as_str().unwrap_or("scratch.ebo");
    let program = Program::link(
        project::configure(files, Source::new(entry, source))?,
        |from, path| project::module(files, from, path),
    )
    .map_err(|e| e.to_string())?;
    if args["mode"] == "types" {
        let a = ebo_runtime::static_check::analyze(&program);
        let errors = a
            .diagnostics
            .iter()
            .map(|(_, p)| p.to_string())
            .collect::<Vec<_>>();
        let types = a
            .bindings
            .iter()
            .map(|(i, t)| format!("{}   {}", program.site(*i), t))
            .collect::<Vec<_>>();
        return Ok(json!({
            "summary": count(errors.len(), "diagnostic"),
            "output": ([errors, types].concat()).join("\n"),
            "detail": count(a.deferred.len(), "deferred check")
        }));
    }
    let mut reader = |from: &str, path: &str| project::load(files, from, path);
    if args["mode"] == "session" {
        use ebo_runtime::program::session::{Checkpoint, Reply};
        let text = |k: &str| args[k].as_str().ok_or_else(|| format!("Missing {k}"));
        let op = args["action"].as_str().unwrap_or("start");
        let state = if op == "start" {
            Checkpoint::start(
                &program,
                &mut reader,
                text("select")?,
                args["id"].as_str().unwrap_or("example"),
            )?
        } else {
            let prior: Checkpoint =
                serde_json::from_str(text("checkpoint")?).map_err(|e| e.to_string())?;
            prior.inspect()?;
            match op {
                "replay" => {
                    prior.replay(&program, &mut reader)?;
                    prior
                }
                "resume" => {
                    let reply = Reply {
                        id: text("request")?.into(),
                        value: serde_json::from_str(text("value")?)
                            .map_err(|e| format!("Enter JSON: {e}"))?,
                    };
                    prior.resume(&program, &mut reader, reply, text("permit")?)?
                }
                _ => return Err("Unknown session operation".into()),
            }
        };
        state.inspect()?;
        return Ok(
            json!({"summary": if state.pending().is_some() {"Waiting"} else {"Complete"}, "action":op,"checkpoint":serde_json::to_string_pretty(&state).map_err(|e|e.to_string())?}),
        );
    }
    let cached = matches!(
        args["host"].as_str(),
        Some("gpt2-cached" | "qwen3-cached" | "gpt2-int8" | "qwen3-int8" | "qwen3-affine")
    );
    let mut prompt = None;
    let mut engine = match args["host"].as_str() {
        Some(
            name @ ("gpt2" | "qwen3" | "gpt2-cached" | "qwen3-cached" | "gpt2-int8" | "qwen3-int8"
            | "qwen3-affine"),
        ) => {
            let mut inputs = decoder::inputs(files, name)?;
            prompt = inputs.get("tokens").map(results::json_value);
            let prior = if cached {
                Some(decoder::prefill(&program, &mut inputs)?)
            } else {
                None
            };
            let mut decoder = Engine::inference(&program, &mut reader, inputs);
            if let Some(cache) = prior {
                decoder.begin_decode(cache, 1)
            }
            decoder
        }
        _ => Engine::new(&program, &mut reader),
    }
    .with_device(Runner::new(Device::Cpu))
    .map_err(|e| e.to_string())?;
    if let Some(host @ ("score" | "rank")) = args["host"].as_str() {
        let key = if host == "rank" {
            "ui/ranker.json"
        } else {
            "neural/scorer.json"
        };
        let model: Model = serde_json::from_str(files[key].as_str().ok_or("Missing model")?)
            .map_err(|e| e.to_string())?;
        engine = if host == "rank" {
            engine.with_live_ranker(LiveRanker::new(model).map_err(|e| e.to_string())?)
        } else {
            engine.with_scorer(
                model,
                Some(Grant::for_route(
                    "https://example.org/review/backward7".to_string(),
                )),
            )
        }
        .map_err(|e| e.to_string())?;
    }
    let select = args["select"].as_str().filter(|s| !s.is_empty());
    let report = if args["mode"] == "checked" {
        engine.run_checked(select)
    } else {
        engine.run(select)
    }
    .map_err(|e| e.to_string())?;
    if cached && (select.is_none() || select == Some("logits")) {
        engine.finish_decode()?;
    }
    let render = |structured| -> Result<String, String> {
        results::emit(&program, &report, structured, None, false)?;
        Ok(BUFFER.with(|b| b.take()))
    };
    let text = render(false)?;
    let mut json: Value = serde_json::from_str(&render(true)?).map_err(|e| e.to_string())?;
    // The normal CLI preview stops at 16 cells. The largest classroom prompt
    // has eight positions and four choices. Keep the last row visible too.
    if prompt.is_some() {
        for (name, value) in &report.values {
            if matches!(name.as_str(), "embedded" | "stack" | "hidden" | "logits")
                && let ebo_runtime::program::Value::Dense(t) = value
                && matches!(t.shape(), [1..=8, 4])
            {
                json["values"][name] = t.preview(32);
            }
        }
    }
    let detail = [
        count(report.values.len(), "binding"),
        count(report.observations.len(), "observation"),
        count(program.modules().len(), "module"),
    ]
    .join(" · ");
    Ok(json!({
        "summary": "Evaluated",
        "detail": detail,
        "output": text,
        "json": json,
        "prompt": prompt,
        "cached": cached,
    }))
}
