//! Bind the tiny teaching checkpoints to the native dense evaluator.
use ebo_binary::{Scalar, Tensor};
use ebo_modules::Program;
use ebo_runtime::{
    program::{Engine, KvCache, Named, Value, quantize_rows},
    tensor::{Float, Precision},
};
use serde_json::Value as Json;
use std::{collections::BTreeMap, rc::Rc};

// The last position is evaluated separately, so even a single run exercises
// the populated cache. Never carry state between independent editor requests.
pub fn prefill(program: &Program, input: &mut BTreeMap<String, Value>) -> Result<KvCache, String> {
    let Some(Value::List(tokens)) = input.get("tokens") else {
        return Err("Missing token IDs".into());
    };
    let (last, prefix) = tokens.split_last().ok_or("Expected at least one token")?;
    let last = last.clone();
    let n = prefix.len();
    let mut cache = KvCache::default();
    if !prefix.is_empty() {
        let mut prefill = input.clone();
        prefill.insert("tokens".into(), Value::List(prefix.to_vec().into()));
        let mut deny = |_: &str, _: &str| Err("A decoder cannot load graphs during prefill".into());
        let mut first = Engine::inference(program, &mut deny, prefill);
        first.begin_decode(cache, n);
        first
            .run_checked(Some("logits"))
            .map_err(|e| e.to_string())?;
        cache = first.finish_decode()?;
    }
    input.insert("tokens".into(), Value::List(vec![last].into()));
    input.insert("position".into(), Value::Integer(n as i64));
    Ok(cache)
}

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
        entries.push(Value::Single(Box::new(Named {
            name: name.clone(),
            origin: key.to_owned(),
            value: Rc::new(read(v)?),
        })));
    }
    Ok(Value::Namespace(entries.into()))
}

pub fn inputs(files: &Json, name: &str) -> Result<BTreeMap<String, Value>, String> {
    let int8 = name.ends_with("-int8");
    let name = name
        .strip_suffix("-int8")
        .or_else(|| name.strip_suffix("-cached"))
        .unwrap_or(name);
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
    let mut weights = namespace(&input, "weights", |v| {
        let shape: Vec<usize> =
            serde_json::from_value(v["shape"].clone()).map_err(|_| "Expected tensor dimensions")?;
        let xs: Vec<f64> = serde_json::from_value(v["values"].clone())
            .map_err(|_| "Expected a numeric weight array")?;
        if shape.len() > 4 || xs.len() > 4096 || ebo_binary::elements(&shape)? != xs.len() {
            return Err("Expected a small array with one value for each cell".into());
        }
        let tensor = match v["dtype"].as_str() {
            Some("U32") => {
                let words = xs
                    .iter()
                    .map(|&x| {
                        let word = x as u32;
                        if word as f64 != x {
                            return Err("Expected an unsigned 32-bit word");
                        }
                        Ok(Scalar::Int(word.into()))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Tensor::from_values("UInt32".parse()?, shape, &words)
            }
            None | Some("F32") => Tensor::from_values(
                "Float32".parse()?,
                shape,
                &xs.into_iter().map(Scalar::Float).collect::<Vec<_>>(),
            ),
            _ => return Err("Expected a U32 or F32 teaching tensor".into()),
        };
        tensor.map(|t| Value::Dense(Box::new(t)))
    })?;
    // Convert the same teaching tensors on each request. The editable source
    // checkpoint stays in Float32, including embeddings and normalizations.
    if int8 && let Value::Namespace(entries) = &mut weights {
        let entries = Rc::make_mut(entries);
        let mut scales = Vec::new();
        for entry in entries.iter_mut() {
            let Value::Single(one) = entry else {
                continue;
            };
            let Named {
                name,
                origin,
                value,
            } = &mut **one;
            let gpt = name.starts_with("h.")
                && [
                    ".attn.c_attn.weight",
                    ".attn.c_proj.weight",
                    ".mlp.c_fc.weight",
                    ".mlp.c_proj.weight",
                ]
                .iter()
                .any(|s| name.ends_with(s));
            let qwen = name.starts_with("model.layers.") && name.ends_with("_proj.weight");
            if !gpt && !qwen {
                continue;
            }
            let Value::Dense(tensor) = value.as_ref() else {
                return Err("Expected a projection matrix".into());
            };
            let key = format!("{name}.scale");
            if input["weights"].get(&key).is_some() {
                return Err(format!("Scale already defined for {name}"));
            }
            let (q, s) = quantize_rows(tensor, gpt)?;
            *value = Rc::new(Value::Dense(Box::new(q)));
            scales.push(Value::Single(Box::new(Named {
                name: key,
                origin: origin.clone(),
                value: Rc::new(Value::Dense(Box::new(s))),
            })));
        }
        entries.extend(scales);
    }
    Ok(BTreeMap::from([
        ("position".to_owned(), Value::Integer(0)),
        ("config".to_owned(), config),
        ("weights".to_owned(), weights),
        (
            "tokens".to_owned(),
            Value::List(ids.into_iter().map(Value::Integer).collect()),
        ),
    ]))
}
