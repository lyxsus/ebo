use ebo_modules::Program;
use ebo_runtime::program::Value;
use serde_json::Value as Json;
use std::fs;
pub type Result<T> = std::result::Result<T, String>;
pub fn link(path: &str) -> Result<Program> {
    let (host, source) = crate::host::Host::open(
        path,
        &fs::read_to_string(path).map_err(|e| e.to_string())?,
        false,
    )?;
    Program::link(source, |f, p| host.import(f, p)).map_err(|e| e.to_string())
}
pub fn decode(j: Json) -> Result<Value> {
    Ok(match j {
        Json::Bool(b) => Value::Bool(b),
        Json::String(s) => Value::String(s),
        Json::Number(n) => Value::Integer(n.as_i64().ok_or("expected signed integer")?),
        Json::Array(a) => Value::List(a.into_iter().map(decode).collect::<Result<_>>()?),
        Json::Object(o) => Value::Record(
            o.into_iter()
                .map(|(k, v)| Ok((k, decode(v)?)))
                .collect::<Result<_>>()?,
        ),
        Json::Null => return Err("use a tagged alternative for null".into()),
    })
}
pub fn encode(v: Value) -> Result<Json> {
    Ok(match v {
        Value::Bool(b) => b.into(),
        Value::Integer(i) => i.into(),
        Value::String(s) => s.into(),
        Value::List(a) => Json::Array(a.into_iter().map(encode).collect::<Result<_>>()?),
        Value::Record(o) => Json::Object(
            o.into_iter()
                .map(|(k, v)| Ok((k, encode(v)?)))
                .collect::<Result<_>>()?,
        ),
        _ => return Err("nonportable application result".into()),
    })
}
pub fn call(p: &Program, f: &str, args: Vec<Json>) -> Result<Json> {
    encode(
        ebo_runtime::program::offline_call(
            p,
            f,
            args.into_iter().map(decode).collect::<Result<_>>()?,
        )
        .map_err(|e| e.to_string())?,
    )
}
pub fn apply(args: Vec<String>) -> Result<bool> {
    let [path, f, input, opts @ ..] = args.as_slice() else {
        return Err("expected apply FILE FUNCTION JSON_ARRAY [--steps N]".into());
    };
    let p = link(path)?;
    let mut a = arguments(input)?;
    let limit = match opts {
        [] => 1,
        [flag, n] if flag == "--steps" && a.len() == 1 => n
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=1000000).contains(n))
            .ok_or("expected 1..1000000 steps")?,
        _ => return Err("expected --steps N with one initial state".into()),
    };
    for _ in 0..limit {
        let mut v = call(&p, f, a)?;
        if opts.is_empty() {
            println!("{v}");
            return Ok(true);
        }
        let data = v.get_mut("value").ok_or("expected tagged step")?.take();
        match v["tag"].as_str() {
            Some("Done") => {
                println!("{data}");
                return Ok(true);
            }
            Some("Continue") => a = vec![data],
            _ => return Err("invalid step tag".into()),
        }
    }
    Err("step budget exhausted".into())
}
fn arguments(input: &str) -> Result<Vec<Json>> {
    let Some(path) = input.strip_prefix('@') else {
        return serde_json::from_str(input).map_err(|e| e.to_string());
    };
    let s = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let value = if path.ends_with(".txt") {
        Json::Array(s.lines().map(Json::from).collect())
    } else if path.ends_with(".jsonl") {
        Json::Array(
            s.lines()
                .enumerate()
                .map(|(i, s)| serde_json::from_str(s).map_err(|e| format!("line {}: {e}", i + 1)))
                .collect::<Result<_>>()?,
        )
    } else {
        serde_json::from_str(&s).map_err(|e| e.to_string())?
    };
    Ok(vec![value])
}
