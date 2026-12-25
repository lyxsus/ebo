//! Offline profiling harness for the checked decoder. The namespace and
//! snapshot loader follow the generation host at 97e34fd. Each new step
//! consumes a supplied token even if greedy selection would have differed.
use ebo_binary::{Archive, Bytes};
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{Engine, Named, Value, weights::ModelCache},
    tensor::{Float, Precision},
};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    rc::Rc,
    time::Instant,
};
type Result<T> = std::result::Result<T, String>;

fn json_file(path: &Path) -> Result<Json> {
    let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}
fn namespace(items: BTreeMap<String, Value>, origin: &str) -> Value {
    Value::Namespace(
        items
            .into_iter()
            .map(|(name, v)| Value::Single(Box::new(Named {
                name,
                origin: origin.into(),
                value: Rc::new(v),
            })))
            .collect::<Vec<_>>()
            .into(),
    )
}
fn weights(root: &Path, config: &Json) -> Result<(Value, ModelCache)> {
    let mut archives = Vec::new();
    let index = root.join("model.safetensors.index.json");
    let mut files = BTreeSet::new();
    let mut map = None;
    if index.try_exists().map_err(|e| e.to_string())? {
        let index = json_file(&index)?;
        let mapping: BTreeMap<String, String> =
            serde_json::from_value(index["weight_map"].clone()).map_err(|e| e.to_string())?;
        files.extend(mapping.values().cloned());
        map = Some(mapping);
    } else {
        files.insert("model.safetensors".to_string());
    }
    let mut tensors = BTreeMap::new();
    for name in files {
        if name.contains(['/', '\\']) || !name.ends_with(".safetensors") {
            return Err("invalid shard filename".into());
        }
        let archive = Archive::decode(Bytes::snapshot(&root.join(&name))?)?;
        for (key, t) in archive.tensors() {
            if map.as_ref().is_some_and(|m| m.get(key) != Some(&name))
                || tensors
                    .insert(key.clone(), Value::Dense(Box::new(t.clone())))
                    .is_some()
            {
                return Err(format!("duplicate or misassigned parameter {key}"));
            }
        }
        archives.push(archive);
    }
    if map.is_some_and(|m| m.len() != tensors.len()) {
        return Err("incomplete checkpoint index".into());
    }
    if config["tie_word_embeddings"] == true
        && !tensors.contains_key("lm_head.weight")
        && let Some(t) = tensors.get("model.embed_tokens.weight")
    {
        tensors.insert("lm_head.weight".into(), t.clone());
    }
    Ok((
        namespace(tensors, "weights"),
        ModelCache::new(&archives, 4 << 30),
    ))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [program, folder, ids, flags, reps] = args.as_slice() else {
        return Err("expected program folder ids flags reps".into());
    };
    let root = Path::new(folder);
    let ids: Vec<i64> = serde_json::from_str(ids).unwrap();
    let cached = flags.contains("cache");
    let metal = flags.contains("metal");

    let now = Instant::now();
    let config = json_file(&root.join("config.json"))?;
    let mut numbers = BTreeMap::new();
    for (k, v) in config.as_object().ok_or("expected config object")? {
        if let Some(i) = v.as_i64() {
            numbers.insert(k.clone(), Value::Integer(i));
        } else if let Some(x) = v.as_f64() {
            numbers.insert(
                k.clone(),
                Value::Float(
                    Float::new(Precision::Float32, x).map_err(|_| "invalid config float")?,
                ),
            );
        }
    }
    let source = fs::read_to_string(program).map_err(|e| e.to_string())?;
    let model = Program::link(
        Source::new(
            program,
            format!("{source}\neboNextId = argmax(logits[count(tokens) - 1])."),
        ),
        |_, _| Err("generation accepts only explicitly supplied checkpoint inputs".into()),
    )
    .map_err(|e| e.to_string())?;
    let (weights, files) = weights(root, &config)?;
    // The control uploads every weight again on each Metal product.
    let copied = flags.contains("copied");
    let cfg = namespace(numbers, "config");

    let load = now.elapsed().as_secs_f64();
    if metal {
        let mut deny = |_: &str, _: &str| Err("no read".into());
        Engine::inference(&model, &mut deny, BTreeMap::new()).enable_dense_metal()?;
    }
    for rep in 0..=reps.parse().unwrap_or(1usize) {
        // Three adjacent pairs, reversing order in the middle pair.
        let fusion = if flags.contains("paired") {
            matches!(rep % 6, 1 | 4 | 5)
        } else {
            !flags.contains("plain")
        };
        let mut cache = ebo_runtime::program::KvCache::default();
        let mut rows = vec![];
        for step in 0..4 {
            let end = ids.len() - 3 + step;
            let start = if cached && step > 0 { end - 1 } else { 0 };
            let current = &ids[start..end];
            ebo_runtime::decoder_profile::take();
            let tick = Instant::now();
            let predicted = {
                let inputs = BTreeMap::from([
                    ("position".into(), Value::Integer(start as i64)),
                    ("weights".into(), weights.clone()),
                    ("config".into(), cfg.clone()),
                    (
                        "tokens".into(),
                        Value::List(current.iter().copied().map(Value::Integer).collect()),
                    ),
                ]);
                let mut deny = |_: &str, _: &str| Err("no read".into());
                let mut engine = Engine::inference(&model, &mut deny, inputs);
                engine.set_fusion(fusion);
                if !copied {
                    engine.use_model_cache(&files);
                }
                if metal {
                    engine.enable_dense_metal()?;
                }
                if cached {
                    engine.begin_decode(std::mem::take(&mut cache), current.len())
                }
                let mut get = |key| {
                    engine
                        .run_checked(Some(key))
                        .map(|mut r| r.values.pop().unwrap().1)
                        .map_err(|e| e.to_string())
                };
                let Value::Dense(logits) = get("logits")? else {
                    return Err("missing logits".into());
                };
                let Value::Integer(id) = get("eboNextId")? else {
                    return Err("missing token".into());
                };
                assert_eq!(
                    logits.shape(),
                    [
                        current.len(),
                        config["vocab_size"].as_u64().unwrap() as usize
                    ]
                );
                if cached {
                    cache = engine.finish_decode()?;
                }
                id
            };
            let ms = tick.elapsed().as_secs_f64() * 1000.;
            rows.push(
                json!({"ms":ms,"id":predicted,"profile":ebo_runtime::decoder_profile::take()}),
            );
        }
        println!(
            "{}",
            json!({"rep":rep,"fusion":fusion,"load":load,"steps":rows})
        );
    }
    Ok(())
}
