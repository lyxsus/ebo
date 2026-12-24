//! One local source and one selected value. No import resolver or host grants.
//! The program is `lang/parallel.ebo`; this is its host.
use ebo_runtime::{
    lang::{Host, Tool},
    program::{
        Value,
        parallel::{MAX_WORKERS, Plan, Policy, SOURCE_LIMIT},
    },
};
use serde_json::json;
use std::io::{Read, Write};

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Parallel {
    plan: Option<Plan>,
}

fn word<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    match value {
        Value::Record(fields) => match fields.get(name) {
            Some(Value::String(text)) => Ok(text.as_str()),
            _ => Err(format!("missing {name}")),
        },
        _ => Err(format!("missing {name}")),
    }
}

fn pretty(value: serde_json::Value) -> Result<Value> {
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    Ok(Value::String(text.into()))
}

impl Host for Parallel {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match primitive {
            "compile" => {
                let file = word(&value, "file")?;
                let mut text = String::new();
                std::fs::File::open(file)
                    .and_then(|f| f.take(SOURCE_LIMIT as u64 + 1).read_to_string(&mut text))
                    .map_err(|e| format!("{file}: {e}"))?;
                self.plan = Some(Plan::compile(file, &text, word(&value, "name")?)?);
                Ok(Value::Null)
            }
            "plan" => {
                let plan = self.plan.as_ref().ok_or("no plan")?;
                pretty(json!({"plan": plan.tasks()}))
            }
            "run" => {
                let device = match word(&value, "device")? {
                    "cpu" => Policy::Cpu,
                    "metal" => Policy::Metal,
                    _ => Policy::Auto,
                };
                let workers = match &value {
                    Value::Record(fields) => match fields.get("workers") {
                        Some(Value::Integer(n)) => (*n as usize).clamp(1, MAX_WORKERS),
                        _ => return Err("missing workers".into()),
                    },
                    _ => return Err("missing workers".into()),
                };
                let plan = self.plan.as_ref().ok_or("no plan")?;
                let result = plan.run(workers, device)?;
                pretty(serde_json::to_value(result).map_err(|e| e.to_string())?)
            }
            "write" => {
                let Value::String(text) = value else {
                    return Err("expected a text".into());
                };
                let mut out = std::io::stdout().lock();
                out.write_all(text.as_bytes())
                    .and_then(|()| out.flush())
                    .map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
            _ => Err(format!("unknown primitive {primitive}")),
        }
    }
}

fn run() -> Result<()> {
    ebo_runtime::memory::configure(None)?;
    let args = std::env::args().skip(1);
    let args: Vec<_> = args.map(|a| Value::String(a.into())).collect();
    let args = Value::List(args.into());
    Tool::named("parallel").run("start", vec![args], &mut Parallel::default())?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
