//! Explicit local checkpoint host. The model and greedy selection are Ebo expressions.
use ebo_binary::{Archive, Bytes};
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{Engine, Value},
    tensor::{Float, Precision},
};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
    rc::Rc,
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
            .map(|(name, v)| Value::Single {
                name,
                origin: origin.into(),
                value: Rc::new(v),
            })
            .collect(),
    )
}
fn weights(root: &Path, config: &Json) -> Result<Value> {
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
                    .insert(key.clone(), Value::Dense(t.clone()))
                    .is_some()
            {
                return Err(format!("duplicate or misassigned parameter {key}"));
            }
        }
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
    Ok(namespace(tensors, "weights"))
}
pub fn run(args: Vec<String>) -> Result<bool> {
    let [program, root, tail @ ..] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let root = Path::new(root);
    let (tokenizer, tail) = match tail {
        [flag, rest @ ..] if flag == "--prompt" => (
            Some(
                tokenizers::Tokenizer::from_file(root.join("tokenizer.json"))
                    .map_err(|e| e.to_string())?,
            ),
            rest,
        ),
        _ => (None, tail),
    };
    let [ids, flag, n, rest @ ..] = tail else {
        return Err(crate::USAGE.into());
    };
    if flag != "--steps" {
        return Err(crate::USAGE.into());
    }
    let steps = n
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=4096).contains(n))
        .ok_or("expected 1 to 4096 generation steps")?;
    let mut explain = false;
    let mut fusion = true;
    let mut plans = BTreeMap::<String, usize>::new();
    let mut metal = false;
    let mut cached = false;
    let mut temp = None;
    let mut k = 0i64;
    let mut p = 1f32;
    let mut seed = 0i64;
    let mut sample = false;
    let mut seen = BTreeSet::new();
    let mut options = vec![];
    let mut args = rest.iter();
    while let Some(flag) = args.next() {
        if !seen.insert(flag) {
            return Err(format!("duplicate {flag}"));
        }
        if flag == "--plan" {
            explain = true;
            continue;
        }
        if flag == "--no-fusion" {
            fusion = false;
            continue;
        }
        if flag == "--kv-cache" {
            cached = true;
            continue;
        }
        let value = args.next().ok_or(crate::USAGE)?;
        match flag.as_str() {
            "--device" => {
                metal = match value.as_str() {
                    "metal" => true,
                    "cpu" => false,
                    _ => return Err("expected cpu or metal".into()),
                }
            }
            "--temperature" => {
                sample = true;
                temp = Some(value.parse::<f32>().map_err(|_| "bad temperature")?)
            }
            "--top-p" => {
                sample = true;
                p = value.parse().map_err(|_| "bad top-p")?
            }
            "--top-k" => {
                sample = true;
                k = value.parse().map_err(|_| "bad top-k")?
            }
            "--seed" => {
                sample = true;
                seed = value.parse().map_err(|_| "bad seed")?
            }
            _ => options.extend([flag.clone(), value.clone()]),
        }
    }
    let temp = temp.unwrap_or(1.);
    if !temp.is_finite()
        || temp < 0.
        || k < 0
        || !(p > 0. && p <= 1.)
        || seed < 0
        || seed.checked_add(steps as i64 - 1).is_none()
    {
        return Err("invalid sampling parameters".into());
    }
    let selection = if sample {
        "sampleToken(logits[length(tokens) - 1],eboTemp,eboK,eboP,eboSeed)"
    } else {
        "argmax(logits[length(tokens) - 1])"
    };
    let rest = options.as_slice();
    let output = match rest {
        [] => None,
        [key, p] if key == "--logits" => Some(p),
        _ => return Err(crate::USAGE.into()),
    };
    let mut tokens: Vec<i64> = if let Some(t) = &tokenizer {
        t.encode(ids.as_str(), false)
            .map_err(|e| e.to_string())?
            .get_ids()
            .iter()
            .copied()
            .map(i64::from)
            .collect()
    } else {
        serde_json::from_str(ids).map_err(|e| format!("expected JSON token IDs: {e}"))?
    };
    let config = json_file(&root.join("config.json"))?;
    let limit = config["max_position_embeddings"]
        .as_u64()
        .or(config["n_positions"].as_u64())
        .unwrap_or(4096)
        .min(65536) as usize;
    let vocab = config["vocab_size"].as_i64().ok_or("missing vocab_size")?;
    if tokens.is_empty()
        || tokens.len() + steps - 1 > limit
        || tokens.iter().any(|&i| i < 0 || i >= vocab)
    {
        return Err("token IDs outside vocabulary or context".into());
    }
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
        Source::new(program, format!("{source}\neboNextId = {selection}.")),
        |_, _| Err("generation accepts only explicitly supplied checkpoint inputs".into()),
    )
    .map_err(|e| e.to_string())?;
    let weights = weights(root, &config)?;
    let cfg = namespace(numbers, "config");
    let mut cache = ebo_runtime::program::KvCache::default();
    let mut generated = vec![];
    let mut saved = BTreeMap::new();
    for step in 0..steps {
        let start = if cached && step > 0 {
            tokens.len() - 1
        } else {
            0
        };
        let current = &tokens[start..];
        let mut inputs = BTreeMap::from([
            ("position".to_string(), Value::Integer(start as i64)),
            ("weights".to_string(), weights.clone()),
            ("config".to_string(), cfg.clone()),
            (
                "tokens".to_string(),
                Value::List(current.iter().copied().map(Value::Integer).collect()),
            ),
        ]);
        if sample {
            for (name, f) in [("eboTemp", temp), ("eboP", p)] {
                inputs.insert(
                    name.into(),
                    Value::Float(
                        Float::new(Precision::Float32, f.into()).map_err(|_| "bad sampler")?,
                    ),
                );
            }
            inputs.insert("eboK".into(), Value::Integer(k));
            inputs.insert("eboSeed".into(), Value::Integer(seed + step as i64));
        }
        let mut deny = |_: &str, _: &str| Err("generation cannot load graphs".to_owned());
        let mut engine = Engine::inference(&model, &mut deny, inputs);
        engine.set_fusion(fusion);
        if metal {
            engine.enable_dense_metal()?;
        }
        if cached {
            engine.begin_decode(std::mem::take(&mut cache), current.len())
        }
        let mut get = |name| {
            engine
                .run_checked(Some(name))
                .map(|mut r| r.values.pop().unwrap().1)
                .map_err(|e| e.to_string())
        };
        let Value::Dense(logits) = get("logits")? else {
            return Err("expected dense logits".into());
        };
        if logits.shape() != [current.len(), vocab as usize] {
            return Err(format!("unexpected logits shape {:?}", logits.shape()));
        }
        let Value::Integer(id) = get("eboNextId")? else {
            return Err("expected a token ID".into());
        };
        if !(0..vocab).contains(&id) {
            return Err("generated token outside vocabulary".into());
        }
        if step == 0 && output.is_some() {
            saved.insert("logits".to_string(), logits);
        }
        if cached {
            cache = engine.finish_decode()?;
        }
        if explain {
            for (op, count) in engine.dense_plans() {
                *plans.entry(op.clone()).or_default() += count
            }
        }
        generated.push(id);
        tokens.push(id);
        if config["eos_token_id"] == id
            || config["eos_token_id"]
                .as_array()
                .is_some_and(|xs| xs.contains(&json!(id)))
        {
            break;
        }
    }
    if let Some(file) = output {
        let bytes = Archive::encode(&saved, BTreeMap::new())?;
        fs::File::create_new(file)
            .and_then(|mut f| f.write_all(bytes.as_slice()))
            .map_err(|e| e.to_string())?;
    }
    let mut report = json!({"generated":generated,"tokens":tokens,"device":if metal{"metal"}else{"cpu"},"precision":"Float32"});
    if explain {
        report["plan"] = json!({"fusion":fusion,"operations":plans})
    }
    if sample {
        report["sampling"] = json!({"temperature":temp,"top_k":k,"top_p":p,"seed":seed});
    }
    if let Some(t) = tokenizer {
        let ids = tokens
            .into_iter()
            .map(u32::try_from)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "invalid tokenizer ID")?;
        report["text"] = json!(t.decode(&ids, true).map_err(|e| e.to_string())?);
    }
    crate::write_stdout(&format!("{report}\n"))
}

pub fn quantize(args: Vec<String>) -> Result<bool> {
    let [input, output] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let archive = Archive::decode(Bytes::snapshot(Path::new(input))?)?;
    let mut tensors = archive.tensors().clone();
    let mut count = 0;
    for (key, t) in archive.tensors() {
        let gpt = key.starts_with("h.")
            && [
                ".attn.c_attn.weight",
                ".attn.c_proj.weight",
                ".mlp.c_fc.weight",
                ".mlp.c_proj.weight",
            ]
            .iter()
            .any(|suffix| key.ends_with(suffix));
        let qwen = key.starts_with("model.layers.") && key.ends_with("_proj.weight");
        if gpt || qwen {
            let (q, s) = ebo_runtime::program::quantize_rows(t, gpt)?;
            if tensors.insert(format!("{key}.scale"), s).is_some() {
                return Err("scale name collision".into());
            }
            tensors.insert(key.clone(), q);
            count += 1
        }
    }
    if count == 0 {
        return Err("no GPT-2 or Qwen projections".into());
    }
    let bytes = Archive::encode(&tensors, archive.metadata().clone())?;
    fs::File::create_new(output)
        .and_then(|mut file| file.write_all(bytes.as_slice()))
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        json!({"quantized":count,"bytes":bytes.as_slice().len()})
    );
    Ok(true)
}
