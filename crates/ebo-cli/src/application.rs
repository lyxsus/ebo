//! An Ebo function sees an immutable dataset. Only the host can commit its proposal.
use crate::{
    app::{Result, decode, encode, link},
    db,
};
use ebo_runtime::{
    program::{Value, offline_call},
    view::Data,
};
use serde_json::{Value as Json, json};
use std::rc::Rc;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn graph(value: Option<Value>) -> Result<String> {
    match value {
        Some(Value::Graph(g)) => Ok(g.dataset.to_ebo()),
        _ => Err("expected a graph in the transaction delta".into()),
    }
}
pub fn invoke(
    p: &ebo_modules::Program,
    file: &str,
    base: &str,
    f: &str,
    input: Json,
    write: bool,
) -> Result<Json> {
    let (revision, text) = db::snapshot(file, base).map_err(err)?;
    let data = Data::new(format!("{file}@{revision}"), db::parse(&text).map_err(err)?);
    let result =
        offline_call(p, f, vec![Value::Graph(Rc::new(data)), decode(input)?]).map_err(err)?;
    if !write {
        return Ok(json!({"revision":revision,"value":encode(result)?}));
    }
    let Value::Record(mut fields) = result else {
        return Err("expected a transaction decision".into());
    };
    let value = encode(fields.remove("value").ok_or("missing decision value")?)?;
    match fields.remove("commit") {
        Some(Value::Bool(false)) if fields.is_empty() => {
            Ok(json!({"revision":revision,"committed":false,"value":value}))
        }
        Some(Value::Bool(true)) if fields.len() == 2 => {
            let del = graph(fields.remove("delete"))?;
            let add = graph(fields.remove("insert"))?;
            let receipt = db::apply_patch(file, revision, del, add).map_err(err)?;
            Ok(
                json!({"revision":receipt["revision"],"committed":true,"value":value,"receipt":receipt}),
            )
        }
        _ => Err("expected commit, value and both delta graphs on approval".into()),
    }
}
pub fn run(args: Vec<String>) -> Result<bool> {
    let [mode, file, base, path, f, input] = args.as_slice() else {
        return Err("expected dataset read|write DB REV FILE FUNCTION JSON".into());
    };
    let write = match mode.as_str() {
        "read" => false,
        "write" => true,
        _ => return Err("expected read or write".into()),
    };
    let result = invoke(
        &link(path)?,
        file,
        base,
        f,
        serde_json::from_str(input).map_err(err)?,
        write,
    )?;
    println!("{result}");
    Ok(true)
}
