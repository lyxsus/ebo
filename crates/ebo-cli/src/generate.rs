//! Explicit local checkpoint host. The model and greedy selection are Ebo expressions.
use choices::{Choices, Form};
use ebo_binary::{Archive, Bytes, Tensor};
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{Engine, Named, Value, weights::ModelCache},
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
    let mut prefill_chunk = None;
    let mut temp = None;
    let mut k = 0i64;
    let mut p = 1f32;
    let mut seed = 0i64;
    let mut sample = false;
    let mut choices = None;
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
            "--prefill-chunk" => {
                prefill_chunk = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .filter(|n| (1..=65536).contains(n))
                        .ok_or("expected --prefill-chunk between 1 and 65536")?,
                );
            }
            "--choices" | "--record" => {
                if choices.replace((Form::of(flag), value)).is_some() {
                    return Err("--choices and --record exclude each other".into());
                }
            }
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
    let rest = options.as_slice();
    let trace = matches!(rest, [key, _] if key == "--trace");
    let output = match rest {
        [] => None,
        [key, p] if trace || key == "--logits" => Some(p),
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
    let stops = stop_tokens(&[&config["eos_token_id"]]);
    let form = choices.map(|(form, _)| form);
    let choices = choices
        .map(|(form, text)| Choices::parse(form, text, tokenizer.as_ref(), &stops, vocab))
        .transpose()?;
    if let (Some(form), Some(choices)) = (form, &choices)
        && choices.longest() > steps
    {
        return Err(format!(
            "{} needs --steps {} to complete every choice",
            form.flag(),
            choices.longest()
        ));
    }
    let mut cursor = choices.as_ref().map(|c| c.start());
    if prefill_chunk.is_some() && !cached {
        return Err("--prefill-chunk requires --kv-cache".into());
    }
    let width = prefill_chunk.unwrap_or(tokens.len());
    let prefix_passes = tokens.len().div_ceil(width) - 1;
    if prefix_passes > 0 && trace {
        return Err(
            "--trace requires a single prefill. Use --logits to concatenate chunk results".into(),
        );
    }
    if prefix_passes > 0
        && output.is_some()
        && tokens.len().saturating_mul(vocab as usize) > 1 << 26
    {
        return Err("chunked --logits exceeds the 67108864 element output limit".into());
    }
    let source = fs::read_to_string(program).map_err(|e| e.to_string())?;
    let selection = choices::selection(sample, cursor.is_some());
    let model = Program::link(
        Source::new(program, format!("{source}\neboNextId = {selection}.")),
        |_, _| Err("generation accepts only explicitly supplied checkpoint inputs".into()),
    )
    .map_err(|e| e.to_string())?;
    let (weights, cache_weights) = weights(root, &config)?;
    let cfg = numeric_config(&config)?;
    let mut cache = ebo_runtime::program::KvCache::default();
    let mut generated = vec![];
    let mut saved = BTreeMap::new();
    let mut prompt_logits = Vec::new();
    let mut fed = 0;
    for pass in 0.. {
        // A prefill chunk contributes to the same KV history. It does
        // not generate a token, consume a seed, or test for EOS.
        let step = generated.len();
        let start = if cached { fed } else { 0 };
        // Forced tokens are read before the one that predicts, so that
        // their vocabulary scores never have to be computed.
        let catch_up = cached && step > 0 && tokens.len() - start > 1;
        let end = if pass < prefix_passes {
            start + width
        } else if catch_up {
            tokens.len() - 1
        } else {
            tokens.len()
        };
        fed = end;
        let current = &tokens[start..end];
        let mut inputs = BTreeMap::from([
            ("position".to_string(), Value::Integer(start as i64)),
            ("weights".to_string(), weights.clone()),
            ("config".to_string(), cfg.clone()),
            ("tokens".to_string(), integers(current)),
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
        if let Some(cursor) = &cursor {
            inputs.insert("eboAllowed".into(), integers(&cursor.allowed()));
        }
        let mut deny = |_: &str, _: &str| Err("generation cannot load graphs".to_owned());
        let mut engine = Engine::inference(&model, &mut deny, inputs);
        engine.set_fusion(fusion);
        engine.use_model_cache(&cache_weights);
        if metal {
            engine.enable_dense_metal()?;
        }
        if cached {
            engine.begin_decode(std::mem::take(&mut cache), current.len())
        }
        if trace && step == 0 {
            engine.trace_folds();
        }
        let mut get = |name| {
            engine
                .run_checked(Some(name))
                .map(|mut r| r.values.pop().unwrap().1)
                .map_err(|e| e.to_string())
        };
        let logits = if catch_up && model.module(0).locals.contains_key("hidden") {
            get("hidden")?;
            None
        } else {
            let Value::Dense(logits) = get("logits")? else {
                return Err("expected dense logits".into());
            };
            if logits.shape() != [current.len(), vocab as usize] {
                return Err(format!("unexpected logits shape {:?}", logits.shape()));
            }
            Some(logits)
        };
        let next = if pass < prefix_passes || catch_up {
            None
        } else {
            let Value::Integer(id) = get("eboNextId")? else {
                return Err("expected a token ID".into());
            };
            if !(0..vocab).contains(&id) {
                return Err("generated token outside vocabulary".into());
            }
            Some(id)
        };
        if let Some(logits) = logits
            && step == 0
            && output.is_some()
        {
            if prefix_passes == 0 {
                saved.insert("logits".to_string(), *logits);
            } else {
                prompt_logits.push(*logits);
                if next.is_some() {
                    let joined = Tensor::concat(&prompt_logits.iter().collect::<Vec<_>>())?;
                    prompt_logits.clear();
                    saved.insert("logits".to_string(), joined);
                }
            }
            if trace {
                let Value::Dense(hidden) = get("hidden")? else {
                    return Err("trace requires a dense hidden binding".into());
                };
                for (i, state) in engine
                    .take_fold_trace()
                    .into_iter()
                    .chain([*hidden])
                    .enumerate()
                {
                    saved.insert(format!("state.{i}"), state);
                }
            }
        }
        if cached {
            cache = engine.finish_decode()?;
        }
        if explain {
            let work = engine.differentiation_report();
            if work["packedProducts"].as_u64().is_some_and(|n| n > 0) {
                for key in ["packedProducts", "packedUploads"] {
                    *plans.entry(key.to_owned()).or_default() +=
                        work[key].as_u64().unwrap_or_default() as usize;
                }
                for key in ["created", "reused"] {
                    plans.insert(
                        format!("packedHandles.{key}"),
                        work["handles"][key].as_u64().unwrap_or_default() as usize,
                    );
                }
            }
            for (op, count) in engine.dense_plans() {
                *plans.entry(op.clone()).or_default() += count
            }
        }
        let Some(id) = next else {
            continue;
        };
        generated.push(id);
        tokens.push(id);
        if let Some(cursor) = &mut cursor {
            cursor.advance(id)?;
            // Tokens without an alternative need no prediction. The next
            // pass reads them together with the one selected here.
            while let Some(id) = cursor.forced()? {
                generated.push(id);
                tokens.push(id);
            }
            if cursor.finished() {
                break;
            }
        } else if stops.contains(&id) || generated.len() == steps {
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
        report["plan"] = json!({"fusion":fusion,"operations":plans});
        if let Some(width) = prefill_chunk {
            report["plan"]["prefill"] = json!({"chunk":width,"passes":prefix_passes+1});
        }
    }
    if sample {
        report["sampling"] = json!({"temperature":temp,"top_k":k,"top_p":p,"seed":seed});
    }
    if let Some(cursor) = &cursor {
        let key = if form == Some(Form::Record) {
            "record"
        } else {
            "choice"
        };
        report[key] = cursor.result(tokenizer.as_ref(), &generated)?;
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

fn integers(ids: &[i64]) -> Value {
    Value::List(ids.iter().copied().map(Value::Integer).collect())
}
/// A checkpoint declares one stop token or a list of them.
fn stop_tokens(sources: &[&Json]) -> BTreeSet<i64> {
    let mut stops = BTreeSet::new();
    for source in sources {
        stops.extend(source.as_i64());
        stops.extend(
            source
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_i64),
        );
    }
    stops
}

pub mod chat;
mod choices;
pub mod investigate;
fn numeric_config(config: &Json) -> Result<Value> {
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
