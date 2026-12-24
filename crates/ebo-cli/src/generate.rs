//! Loading a local checkpoint. The loops over its passes are `lang/generate.ebo`.
use ebo_binary::{Archive, Bytes};
use ebo_runtime::{
    program::{Named, Value, weights::ModelCache},
    tensor::{Float, Precision},
};
use serde_json::Value as Json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    rc::Rc,
};
type Result<T> = std::result::Result<T, String>;

pub(crate) fn json_file(path: &Path) -> Result<Json> {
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
// The packed arrays have no mode tag of their own. A declared
// quantization scheme must agree with the decoder that consumes them.
fn check_affine_config(config: &Json, name: &str) -> Result<()> {
    fn group(info: &Json, name: &str) -> Result<()> {
        if info["bits"] != 4
            || info["group_size"] != 64
            || info.get("mode").is_some_and(|v| v != "affine")
        {
            return Err(format!(
                "{name} requires affine 4-bit group_size 64 in config.json"
            ));
        }
        Ok(())
    }
    for label in ["quantization", "quantization_config"] {
        if let Some(info) = config.get(label) {
            group(info, name)?;
            if let Some(custom) = info.get(name) {
                group(custom, name)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn weights(root: &Path, config: &Json) -> Result<(Value, ModelCache)> {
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
    for (key, x) in &tensors {
        if let Some(name) = key.strip_suffix(".weight")
            && matches!(x,Value::Dense(t) if t.dtype().to_string()=="UInt32")
            && tensors.contains_key(&format!("{name}.scales"))
            && tensors.contains_key(&format!("{name}.biases"))
        {
            check_affine_config(config, name)?;
        }
    }
    if config["tie_word_embeddings"] == true
        && !tensors.contains_key("lm_head.weight")
        && let Some(t) = tensors.get("model.embed_tokens.weight")
    {
        tensors.insert("lm_head.weight".into(), t.clone());
        for key in ["scales", "biases"] {
            if let Some(meta) = tensors.get(&format!("model.embed_tokens.{key}")).cloned()
                && tensors.insert(format!("lm_head.{key}"), meta).is_some()
            {
                return Err(format!("ambiguous tied output {key}"));
            }
        }
    }
    // Bounded to one decode. The budget covers validated group pairs and
    // possible Metal buffers, while the input files stay privately mapped.
    let cache = ModelCache::new(&archives, usize::try_from(4u64 << 30).unwrap_or(usize::MAX));
    Ok((namespace(tensors, "weights"), cache))
}
pub(crate) mod investigate;
pub(crate) fn numeric_config(config: &Json) -> Result<Value> {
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
    Ok(namespace(numbers, "config"))
}
