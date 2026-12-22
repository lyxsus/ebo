//! Bind the tiny teaching checkpoints to the native dense evaluator.
use ebo_binary::{Scalar, Tensor};
use ebo_runtime::{
    program::Value,
    tensor::{Float, Precision},
};
use serde_json::Value as Json;
use std::{collections::BTreeMap, rc::Rc};

fn namespace(
    input: &Json,
    key: &str,
    read: impl Fn(&Json) -> Result<Value, String>,
) -> Result<Value, String> {
    let mut entries = vec![];
    for (name, v) in input[key]
        .as_object()
        .ok_or_else(|| format!("Expected {key} in the teaching checkpoint"))?
    {
        entries.push(Value::Single {
            name: name.clone(),
            origin: key.to_owned(),
            value: Rc::new(read(v)?),
        });
    }
    Ok(Value::Namespace(entries))
}

pub fn inputs(files: &Json, name: &str) -> Result<BTreeMap<String, Value>, String> {
    let src = files[format!("transformers/{name}.json")]
        .as_str()
        .ok_or("Missing teaching checkpoint")?;
    let input: Json = serde_json::from_str(src).map_err(|e| e.to_string())?;
    let ids: Vec<i64> =
        serde_json::from_value(input["tokens"].clone()).map_err(|_| "Use a list of token IDs")?;
    if !(1..=8).contains(&ids.len()) || ids.iter().any(|id| !(0..4).contains(id)) {
        return Err("Use one to eight token IDs, each between 0 and 3".into());
    }
    let config = namespace(&input, "config", |v| {
        if let Some(i) = v.as_i64() {
            return Ok(Value::Integer(i));
        }
        Float::new(
            Precision::Float32,
            v.as_f64().ok_or("Expected a numeric setting")?,
        )
        .map(Value::Float)
        .map_err(|_| "Invalid floating point setting".into())
    })?;
    let weights = namespace(&input, "weights", |v| {
        let shape: Vec<usize> =
            serde_json::from_value(v["shape"].clone()).map_err(|_| "Expected tensor dimensions")?;
        let xs: Vec<f64> = serde_json::from_value(v["values"].clone())
            .map_err(|_| "Expected a numeric weight array")?;
        if shape.len() > 4 || xs.len() > 4096 || ebo_binary::elements(&shape)? != xs.len() {
            return Err("Expected a small array with one value for each cell".into());
        }
        Tensor::from_values(
            "Float32".parse()?,
            shape,
            &xs.into_iter().map(Scalar::Float).collect::<Vec<_>>(),
        )
        .map(Value::Dense)
    })?;
    Ok(BTreeMap::from([
        ("config".to_owned(), config),
        ("weights".to_owned(), weights),
        (
            "tokens".to_owned(),
            Value::List(ids.into_iter().map(Value::Integer).collect()),
        ),
    ]))
}
