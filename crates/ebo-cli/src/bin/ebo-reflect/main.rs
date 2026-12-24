//! Offline proof-producing reflection experiment. Replay needs no optimizer.
//! The program is `lang/reflect.ebo`; this is its host.
mod replay;
mod resolve;
use ebo_modules::{Program, Source, content_id};
use ebo_runtime::{
    compiler::COMPILER,
    lang::{Host, Tool},
    program::{Value, offline_call},
    self_host::TYPES,
};
use serde_json::json;
use std::io::{Read, Write};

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
type Outcome<T> = std::result::Result<T, String>;

fn field<'a>(value: &'a Value, name: &str) -> Outcome<&'a Value> {
    match value {
        Value::Record(fields) => fields.get(name),
        _ => None,
    }
    .ok_or_else(|| format!("missing {name}"))
}

fn word(value: &Value) -> Outcome<&str> {
    match value {
        Value::String(text) => Ok(text.as_str()),
        _ => Err("expected a text".into()),
    }
}

fn text(text: impl Into<String>) -> Value {
    Value::String(text.into().into())
}

/// The resolved rows of a function, for the checker of open equations.
fn rows(rows: &[resolve::Row]) -> Outcome<Value> {
    let rows = rows.iter().map(|n| {
        ebo_runtime::program::decode(json!({
            "op": n.op, "left": n.left, "right": n.right, "number": n.number
        }))
    });
    Ok(Value::List(rows.collect::<Outcome<Vec<_>>>()?.into()))
}

/// What the program has read so far.
#[derive(Default)]
struct Reflection {
    source: String,
    selected: String,
    rows: Vec<resolve::Row>,
    open: Option<[(String, Vec<resolve::Row>); 2]>,
}

impl Reflection {
    fn graph(&self) -> Value {
        resolve::graph(&self.source, &self.selected, &self.rows)
    }
}

fn dataset(value: Value) -> Outcome<String> {
    let Value::Graph(g) = value else {
        return Err("expected a graph".into());
    };
    Ok(g.dataset.to_ebo())
}

impl Host for Reflection {
    fn perform(&mut self, primitive: &str, value: Value) -> Outcome<Value> {
        match primitive {
            "quote" => {
                let source = read(word(&value)?, 65536)?;
                let syntax = ebo_runtime::syntax_graph::ResourceSyntax::expression(&source)?;
                Ok(text(syntax.reflect().dataset.to_ebo()))
            }
            "runGraph" => {
                let quoted = matches!(field(&value, "quoted")?, Value::Bool(true));
                run_graph(word(field(&value, "file")?)?, quoted).map(text)
            }
            "openGraph" => {
                self.source = read(word(field(&value, "file")?)?, 65536)?;
                self.selected = word(field(&value, "name")?)?.into();
                self.rows = resolve::build(&self.source, &self.selected, true)?;
                Ok(text(dataset(self.graph())?))
            }
            "rows" => {
                self.source = read(word(field(&value, "file")?)?, 65536)?;
                self.selected = word(field(&value, "name")?)?.into();
                self.rows = resolve::read(&self.source, &self.selected)?;
                Ok(Value::Null)
            }
            "graphText" => Ok(text(dataset(self.graph())?)),
            "optimize" => {
                let out = produce("optimize", vec![self.graph()])?;
                let cert = replay::Certificate {
                    source: content_id(self.source.as_bytes()),
                    selected: self.selected.clone(),
                    proof: serde_json::from_str(&out).map_err(|e| e.to_string())?,
                };
                replay::check(&self.source, &self.selected, &self.rows, &cert)?;
                serde_json::to_string_pretty(&cert)
                    .map(text)
                    .map_err(|e| e.to_string())
            }
            "replayClosed" => {
                let cert: replay::Certificate =
                    serde_json::from_str(&read(word(&value)?, 5 << 20)?)
                        .map_err(|e| e.to_string())?;
                let report = replay::check(&self.source, &self.selected, &self.rows, &cert)?;
                Ok(text(report.to_string()))
            }
            "open" => {
                let source = read(word(field(&value, "file")?)?, 65536)?;
                let left = word(field(&value, "left")?)?;
                let right = word(field(&value, "right")?)?;
                let a = resolve::build(&source, left, true)?;
                let b = resolve::build(&source, right, true)?;
                let answer = [
                    ("left", rows(&a)?),
                    ("right", rows(&b)?),
                    ("source", text(content_id(source.as_bytes()))),
                ];
                self.open = Some([(left.into(), a), (right.into(), b)]);
                self.source = source;
                Ok(Value::Record(
                    answer.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                ))
            }
            "proveOpen" => {
                let [(left, a), (right, b)] = self.open.as_ref().ok_or("nothing is open")?;
                let graphs = vec![
                    resolve::graph(&self.source, left, a),
                    resolve::graph(&self.source, right, b),
                    value,
                ];
                let proof = produce("proveOpen", graphs)?;
                let proof = serde_json::from_str(&proof).map_err(|e| e.to_string())?;
                ebo_runtime::program::decode(proof)
            }
            "certificate" => {
                let cert = read(word(&value)?, 1 << 20)?;
                let cert = serde_json::from_str(&cert).map_err(|e| e.to_string())?;
                ebo_runtime::program::decode(cert)
            }
            "write" => {
                let mut out = std::io::stdout().lock();
                out.write_all(word(&value)?.as_bytes())
                    .and_then(|()| out.flush())
                    .map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
            _ => Err(format!("unknown primitive {primitive}")),
        }
    }
}

/// Rebuild a program from a graph, check its code and run it.
fn run_graph(file: &str, quoted: bool) -> Outcome<String> {
    let data = ebo_data::Dataset::parse(&read(file, 5 << 20)?).map_err(|e| e.message)?;
    if data.named_graphs().len() != 0 || data.triple_count() > 4096 {
        return Err("expected one bounded default graph".into());
    }
    let g = Value::Graph(std::rc::Rc::new(ebo_runtime::view::Data::new(
        "input".into(),
        data,
    )));
    let text = produce(if quoted { "scalar" } else { "rebuild" }, vec![g])?;
    let wire = ebo_runtime::compiler::compile(&text)?;
    let checked = ebo_code::verify(&text, wire.as_bytes())?;
    Ok(
        json!({"reconstructed":text,"receipt":checked.receipt(),"value":checked.execute()?})
            .to_string(),
    )
}

fn run() -> Outcome<()> {
    ebo_runtime::memory::configure(None)?;
    let args: Vec<_> = std::env::args().skip(1).map(text).collect();
    let args = Value::List(args.into());
    Tool::named("reflect").run("start", vec![args], &mut Reflection::default())?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
