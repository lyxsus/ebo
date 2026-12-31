//! What `ebo model` needs from the host: the document formats, the tokenizer,
//! the chat template and the model itself. The program is `lang/model.ebo`.
use super::{System, err, field, items, list, record, size, text, values::word};
use crate::{
    app::Result,
    generate::{
        self,
        investigate::{Template, encode},
    },
    host,
};
use ebo_binary::{Archive, Bytes, Tensor};
use ebo_modules::{Program, Source};
use ebo_runtime::neural::device::Device;
use ebo_runtime::{
    lang::{Host, Tool},
    program::{Engine, KvCache, Value, weights::ModelCache},
    tensor::{Float, Precision},
};
use serde::de::{Deserializer, Error, MapAccess, Visitor};
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{IsTerminal, Write},
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokenizers::Tokenizer;

/// The decoder that a policy of `investigate` is added to.
const DECODER: &str = include_str!("../../../../examples/transformers/qwen3-affine.ebo");

pub fn run(op: &str, args: &[String]) -> Result<bool> {
    let arguments = vec![text(op), list(args.iter().map(|a| text(a.as_str())))];
    let tool = match op {
        "generate" | "chat" => "generate",
        _ => "model",
    };
    Tool::named(tool).run("start", arguments, &mut Model::default())?;
    Ok(true)
}

mod mlx;

struct Checkpoint {
    weights: Value,
    config: Value,
    cache: ModelCache,
    kv: KvCache,
    #[cfg(unix)]
    identity: Option<[u8; 32]>,
}

/// What a generation keeps of its passes to write at the end.
#[derive(Default)]
struct Saved {
    tensors: BTreeMap<String, Tensor>,
    prompt: Vec<Tensor>,
    plans: BTreeMap<String, usize>,
}

struct Quantized {
    archive: Archive,
    tensors: BTreeMap<String, Tensor>,
}

struct Model {
    backend: mlx::Backend,
    bundled_affine: bool,
    program: Option<Program>,
    template: Option<Template>,
    saved: Saved,
    tokenizer: Option<Tokenizer>,
    policy: Option<Program>,
    checkpoint: Option<Checkpoint>,
    cached_device: Option<Device>,
    kv_policy: Option<crate::kv::Policy>,
    quantized: Option<Quantized>,
    system: System,
    started: Instant,
}
impl Default for Model {
    fn default() -> Self {
        Self {
            backend: mlx::Backend::default(),
            bundled_affine: false,
            program: None,
            template: None,
            saved: Saved::default(),
            tokenizer: None,
            policy: None,
            checkpoint: None,
            cached_device: None,
            kv_policy: None,
            quantized: None,
            system: System::default(),
            started: Instant::now(),
        }
    }
}

const DENSE: &str = include_str!("../../../../examples/transformers/qwen3-cached.ebo");

/// The sampler's inputs, or none.
fn sampling(value: &Value, inputs: &mut BTreeMap<String, Value>) -> Result<()> {
    if matches!(value, Value::Null) {
        return Ok(());
    }
    for (name, key) in [
        ("eboTemp", "temp"),
        ("eboP", "p"),
        ("eboK", "k"),
        ("eboSeed", "seed"),
    ] {
        inputs.insert(name.into(), field(value, key)?.clone());
    }
    Ok(())
}

use ebo_runtime::program::host_values::flag;

/// The inputs that a pass over some tokens takes.
fn pass_inputs(value: &Value, c: &Checkpoint) -> Result<(BTreeMap<String, Value>, usize)> {
    let given = field(value, "inputs")?;
    let tokens = field(given, "tokens")?;
    let count = items(tokens)?.len();
    let mut inputs = BTreeMap::from([
        ("position".to_string(), field(given, "position")?.clone()),
        ("tokens".to_string(), tokens.clone()),
        ("weights".to_string(), c.weights.clone()),
        ("config".to_string(), c.config.clone()),
    ]);
    sampling(field(value, "sample")?, &mut inputs)?;
    match field(value, "allowed")? {
        Value::Null => {}
        allowed => {
            inputs.insert("eboAllowed".into(), allowed.clone());
        }
    }
    Ok((inputs, count))
}

impl Model {
    fn select_backend(&mut self, options: &Value) -> Result<Value> {
        let requested = word(field(options, "requested")?)?;
        let mut cached = flag(options, "cached")?;
        let mut reasons = Vec::new();
        let mut selected = None;
        if matches!(requested, "auto" | "mlx") {
            let root = Path::new(word(field(options, "root")?)?);
            // The bundled policy module includes training and adapter branches.
            // Its first-order inference variant uses the same packed checkpoint.
            let packed;
            let program = if self.bundled_affine {
                packed = Program::link(
                    Source::new(
                        "qwen3-cached-4bit.ebo",
                        include_str!("../../../../examples/transformers/qwen3-cached-4bit.ebo"),
                    ),
                    |_, _| Err("no imports in packed inference".into()),
                )
                .map_err(err)?;
                &packed
            } else {
                self.program.as_ref().ok_or("no linked decoder")?
            };
            match mlx::Backend::prepare(program, root, options, requested == "auto", &mut cached) {
                Ok(backend) => {
                    self.backend = backend;
                    selected = Some("mlx");
                }
                Err(reason) if requested == "auto" => reasons.push(reason),
                Err(reason) => return Err(reason),
            }
        }
        let device = if let Some(device) = selected {
            device
        } else {
            let (native, fallback) = crate::modules::select_device(
                crate::modules::device(requested)?,
                ebo_runtime::program::probe_metal,
            )?;
            reasons.extend(fallback);
            if native == Device::Metal {
                "metal"
            } else {
                "cpu"
            }
        };
        if cached && device == "mlx" && std::env::var("EBO_KV_BACKEND").as_deref() == Ok("paged") {
            return Err("paged KV requires exact CPU attention".into());
        }
        self.cached_device = match (cached, device) {
            (true, "cpu") => Some(Device::Cpu),
            (true, "metal") => Some(Device::Metal),
            _ => None,
        };
        let fallback = if reasons.is_empty() {
            Value::Null
        } else {
            text(reasons.join(" / "))
        };
        Ok(list(
            [text(device), fallback, Value::Bool(cached)].into_iter(),
        ))
    }

    /// One pass of `generate`: the predicted token, or null for a pass that
    /// only extends the cache.
    fn generate_pass(&mut self, value: &Value) -> Result<Value> {
        let model = self.program.as_ref().ok_or("no program")?;
        let c = self.checkpoint.as_mut().ok_or("no checkpoint is open")?;
        let (inputs, count) = pass_inputs(value, c)?;
        let vocab = size(field(value, "vocab")?)?;
        let [
            cached,
            prefill,
            catch_up,
            first,
            output,
            chunked,
            trace,
            explain,
        ] = [
            "cached", "prefill", "catchUp", "first", "output", "chunked", "trace", "explain",
        ]
        .map(|name| flag(value, name));
        let (cached, prefill, catch_up, first) = (cached?, prefill?, catch_up?, first?);
        let (output, chunked, trace, explain) = (output?, chunked?, trace?, explain?);
        // Only a complete first, non-predicting chunk is eligible. Constrained
        // or sampled graphs may inspect extra host inputs, so never reuse them.
        #[cfg(unix)]
        let prefix = if let Some(identity) = c.identity
            && cached
            && prefill
            && first
            && c.kv.position() == 0
            && !trace
            && matches!(field(value, "sample")?, Value::Null)
            && matches!(field(value, "allowed")?, Value::Null)
        {
            Some(crate::kv::prefix::Prefix::open(
                identity,
                items(&inputs["tokens"])?,
                flag(value, "fusion")?,
            )?)
        } else {
            None
        };
        #[cfg(unix)]
        let mut restored = None;
        #[cfg(unix)]
        if let Some(ref store) = prefix {
            let policy = self.kv_policy.as_mut().ok_or("missing KV policy")?;
            if let Some(history) =
                store.read(policy.budget.as_ref().ok_or("expected paged KV")?, count)?
            {
                policy.hit = true;
                if explain {
                    self.saved.plans.insert("kv/restored".into(), count);
                }
                if !output {
                    c.kv = history;
                    return Ok(Value::Null);
                }
                // Logit exports always evaluate every requested row. Subsequent
                // chunks still consume the restored history.
                restored = Some(history);
            }
        }
        let mut deny = |_: &str, _: &str| Err("generation cannot load graphs".to_owned());
        let mut engine = Engine::inference(model, &mut deny, inputs);
        engine.set_fusion(flag(value, "fusion")?);
        engine.use_model_cache(&c.cache);
        if flag(value, "metal")? {
            engine.enable_dense_metal()?;
        }
        if cached {
            engine.begin_decode(std::mem::take(&mut c.kv), count)
        }
        if trace && first {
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
            if logits.shape() != [count, vocab] {
                return Err(format!("unexpected logits shape {:?}", logits.shape()));
            }
            Some(logits)
        };
        let next = if prefill || catch_up {
            Value::Null
        } else {
            let Value::Integer(id) = get("eboNextId")? else {
                return Err("expected a token ID".into());
            };
            if !(0..vocab as i64).contains(&id) {
                return Err("generated token outside vocabulary".into());
            }
            Value::Integer(id)
        };
        if let Some(logits) = logits
            && first
            && output
        {
            if !chunked {
                self.saved.tensors.insert("logits".to_string(), *logits);
            } else {
                self.saved.prompt.push(*logits);
                if !matches!(next, Value::Null) {
                    let parts = std::mem::take(&mut self.saved.prompt);
                    let joined = Tensor::concat(&parts.iter().collect::<Vec<_>>())?;
                    self.saved.tensors.insert("logits".to_string(), joined);
                }
            }
            if trace {
                let Value::Dense(hidden) = get("hidden")? else {
                    return Err("trace requires a dense hidden binding".into());
                };
                let states = engine.take_fold_trace().into_iter().chain([*hidden]);
                for (i, state) in states.enumerate() {
                    self.saved.tensors.insert(format!("state.{i}"), state);
                }
            }
        }
        if cached {
            let next_cache = engine.finish_decode()?;
            #[cfg(unix)]
            let next_cache = if let Some(loaded) = restored {
                loaded
            } else {
                if let Some(store) = prefix
                    && store.write(&next_cache)?
                {
                    if let Some(policy) = &mut self.kv_policy {
                        policy.saved = true;
                    }
                    if explain {
                        self.saved.plans.insert("kv/saved".into(), count);
                    }
                }
                next_cache
            };
            c.kv = next_cache;
        }
        if explain {
            let plans = &mut self.saved.plans;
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
        Ok(next)
    }

    /// One pass of `chat`: the value of the binding that the program names, or
    /// null if it is no integer.
    fn chat_pass(&mut self, value: &Value) -> Result<Value> {
        let model = self.program.as_ref().ok_or("no program")?;
        let c = self.checkpoint.as_mut().ok_or("no checkpoint is open")?;
        let (inputs, count) = pass_inputs(value, c)?;
        let mut deny = |_: &str, _: &str| Err("chat cannot load graphs".to_owned());
        let mut engine = Engine::inference(model, &mut deny, inputs);
        engine.use_model_cache(&c.cache);
        if flag(value, "metal")? {
            engine.enable_dense_metal()?;
        }
        engine.begin_decode(std::mem::take(&mut c.kv), count);
        let found = engine.select(word(field(value, "name")?)?).map_err(err)?;
        c.kv = engine.finish_decode()?;
        Ok(match found {
            Value::Integer(id) => Value::Integer(id),
            _ => Value::Null,
        })
    }

    fn decode_text(&self, ids: &Value, skip: bool) -> Result<String> {
        let ids = items(ids)?.iter().map(|id| match id {
            Value::Integer(id) => u32::try_from(*id).map_err(|_| "invalid tokenizer ID"),
            _ => Err("invalid tokenizer ID"),
        });
        let ids = ids.collect::<std::result::Result<Vec<_>, _>>()?;
        self.tokenizer()?.decode(&ids, skip).map_err(err)
    }

    fn tokenizer(&self) -> Result<&Tokenizer> {
        self.tokenizer.as_ref().ok_or_else(|| "no tokenizer".into())
    }

    fn quantized(&mut self) -> Result<&mut Quantized> {
        self.quantized.as_mut().ok_or_else(|| "no archive".into())
    }

    /// Run the policy on one chunk of tokens, or on its search inputs alone.
    fn select(&mut self, value: &Value) -> Result<Value> {
        let policy = self.policy.as_ref().ok_or("no policy")?;
        let name = word(field(value, "name")?)?;
        let Value::Record(given) = field(value, "inputs")? else {
            return Err("expected inputs".into());
        };
        let mut inputs: BTreeMap<String, Value> = given
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let count = match field(value, "count")? {
            Value::Null => None,
            n => Some(size(n)?),
        };
        let chunk = match inputs.get("tokens") {
            Some(tokens) => Some(items(tokens)?.len()),
            None => None,
        };
        let checkpoint = chunk.and(self.checkpoint.as_mut());
        if let Some(c) = &checkpoint {
            inputs.insert("weights".into(), c.weights.clone());
            inputs.insert("config".into(), c.config.clone());
        }
        let mut deny = |_: &str, _: &str| Err("no graph access".to_owned());
        let mut engine = Engine::inference(policy, &mut deny, inputs);
        let Some(c) = checkpoint else {
            return choose(&mut engine, name, count.ok_or("expected a count")?);
        };
        engine.use_model_cache(&c.cache);
        engine.set_fusion(true);
        if matches!(value, Value::Record(f) if matches!(f.get("metal"), Some(Value::Bool(true)))) {
            engine.enable_dense_metal()?;
        }
        engine.begin_decode(std::mem::take(&mut c.kv), chunk.unwrap_or_default());
        let found = match count {
            Some(n) => choose(&mut engine, name, n)?,
            None => {
                engine.select(name).map_err(err)?;
                Value::Null
            }
        };
        c.kv = engine.finish_decode()?;
        Ok(found)
    }
}

/// A binding that names one of `n` candidates.
fn choose(engine: &mut Engine<'_>, name: &str, n: usize) -> Result<Value> {
    let Value::Integer(i) = engine.select(name).map_err(err)? else {
        return Err(format!("{name} must return an integer"));
    };
    if usize::try_from(i).is_ok_and(|i| i < n) {
        Ok(Value::Integer(i))
    } else {
        Err(format!("{name} outside candidate set"))
    }
}

/// The byte range of each word of a text.
fn word_spans(source: &str) -> Value {
    let at =
        |word: &str| Value::Integer((word.as_ptr() as usize - source.as_ptr() as usize) as i64);
    list(source.split_whitespace().map(|word| {
        let start = at(word);
        let end = at(&word[word.len()..]);
        list([start, end].into_iter())
    }))
}

fn slices(value: &Value) -> Result<Value> {
    let source = word(field(value, "text")?)?;
    let ranges = items(field(value, "ranges")?)?.iter().map(|range| {
        let [start, end] = items(range)? else {
            return Err("expected a range".into());
        };
        let part = source.get(size(start)?..size(end)?);
        Ok(text(part.ok_or("range outside the text")?))
    });
    Ok(list(ranges.collect::<Result<Vec<_>>>()?.into_iter()))
}

fn pdf_pages(bytes: &Bytes) -> Result<Value> {
    let count = pdf_extract::Document::load_mem(bytes.as_slice())
        .map_err(err)?
        .get_pages()
        .len();
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes.as_slice()).map_err(err)?;
    Ok(record([
        ("count", Value::Integer(count as i64)),
        ("pages", list(pages.into_iter().map(text))),
    ]))
}

/// An option's number as its type reads it, or null. A float comes with its
/// text, and one that is not finite has the value -1.
fn number(kind: &str, given: &str) -> Result<Value> {
    Ok(match kind {
        "f32" => match given.parse::<f32>() {
            Ok(x) => {
                let value = if x.is_finite() {
                    Value::Float(Float::new(Precision::Float32, x.into()).map_err(err)?)
                } else {
                    Value::Integer(-1)
                };
                record([
                    ("value", value),
                    ("text", text(serde_json::to_string(&x).map_err(err)?)),
                ])
            }
            Err(_) => Value::Null,
        },
        "usize" => given
            .parse::<usize>()
            .ok()
            .and_then(|n| i64::try_from(n).ok())
            .map_or(Value::Null, Value::Integer),
        "i64" => given.parse().map_or(Value::Null, Value::Integer),
        _ => return Err("unknown number type".into()),
    })
}

/// Record fields in the order written, which is the order generated.
struct Fields(Vec<(String, Vec<Json>)>);
impl<'de> serde::Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(source: D) -> std::result::Result<Self, D::Error> {
        struct Ordered;
        impl<'de> Visitor<'de> for Ordered {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object from field names to arrays of allowed values")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Fields, M::Error> {
                let mut fields: Vec<(String, Vec<Json>)> = vec![];
                while let Some((name, values)) = map.next_entry()? {
                    if fields.iter().any(|(other, _)| *other == name) {
                        return Err(M::Error::custom(format!("field {name:?} repeats")));
                    }
                    fields.push((name, values));
                }
                Ok(Fields(fields))
            }
        }
        source.deserialize_map(Ordered)
    }
}

fn raw(value: &Value) -> Result<&Bytes> {
    match value {
        Value::Bytes(bytes) => Ok(bytes),
        _ => Err("expected bytes".into()),
    }
}

impl Host for Model {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        Ok(match primitive {
            "contents" => {
                let file = fs::File::open(word(field(&value, "path")?)?).map_err(err)?;
                let limit = size(field(&value, "limit")?)? as u64;
                let (found, whole) = host::most(file, limit)?;
                record([
                    ("bytes", Value::Bytes(Bytes::from(found).into())),
                    ("whole", Value::Bool(whole)),
                ])
            }
            "textOf" => text(std::str::from_utf8(raw(&value)?.as_slice()).map_err(err)?),
            "pdfPages" => pdf_pages(raw(&value)?)?,
            "htmlTexts" => {
                let html = scraper::Html::parse_document(word(field(&value, "text")?)?);
                let selector = word(field(&value, "selector")?)?;
                let selector = scraper::Selector::parse(selector).map_err(err)?;
                list(html.select(&selector).flat_map(|e| e.text()).map(text))
            }
            "wordSpans" => word_spans(word(&value)?),
            "byteSlices" => slices(&value)?,
            "pageEnd" => {
                let source = word(field(&value, "text")?)?;
                let part = source.get(size(field(&value, "start")?)?..);
                record([
                    ("end", Value::Integer(source.len() as i64)),
                    ("text", text(part.ok_or("range outside the text")?)),
                ])
            }
            "tokenizer" => {
                let file = Path::new(word(&value)?).join("tokenizer.json");
                self.tokenizer = Some(Tokenizer::from_file(file).map_err(err)?);
                Value::Null
            }
            "encode" => {
                let ids = encode(self.tokenizer()?, word(&value)?)?;
                list(ids.into_iter().map(Value::Integer))
            }
            // One message of a user, in the checkpoint's own template.
            "render" => {
                let template = Template::open(Path::new(word(field(&value, "root")?)?))?;
                let message: Json =
                    json!({"role": "user", "content": word(field(&value, "message")?)?});
                text(template.render(&[message], false)?)
            }
            "linkPolicy" => {
                let file = word(field(&value, "file")?)?;
                let source = word(field(&value, "source")?)?;
                let source = Source::new(file, format!("{DECODER}\n{source}"));
                let program = Program::link(source, |_, _| Err("local policy only".into()));
                self.policy = Some(program.map_err(err)?);
                Value::Null
            }
            "choose" | "modelPass" => self.select(&value)?,
            "number" => number(word(field(&value, "kind")?)?, word(field(&value, "text")?)?)?,
            "tokenIds" => {
                let ids: Vec<i64> = serde_json::from_str(word(&value)?).map_err(err)?;
                list(ids.into_iter().map(Value::Integer))
            }
            // The text of a JSON file, if it reads as JSON.
            "jsonText" => {
                let path = word(&value)?;
                let data = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
                serde_json::from_slice::<Json>(&data).map_err(err)?;
                text(String::from_utf8(data).map_err(err)?)
            }
            "readNamed" => {
                let path = word(&value)?;
                text(fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?)
            }
            "bundled" => {
                self.bundled_affine = word(&value)? == "qwen3-affine.ebo";
                text(if self.bundled_affine { DECODER } else { DENSE })
            }
            // Link a program that takes its inputs from the host alone. The
            // answer says whether it binds `hidden`.
            "linkModel" => {
                let message = word(field(&value, "message")?)?.to_owned();
                let source = word(field(&value, "source")?)?;
                let source = Source::new(word(field(&value, "file")?)?, source);
                let program = Program::link(source, |_, _| Err(message.clone().into()));
                let program = program.map_err(err)?;
                let hidden = program.module(0).locals.contains_key("hidden");
                self.program = Some(program);
                Value::Bool(hidden)
            }
            "generatePass" => {
                let start = std::env::var_os("EBO_TIME_PASSES").map(|_| Instant::now());
                let next = match &mut self.backend {
                    mlx::Backend::Native => self.generate_pass(&value)?,
                    mlx::Backend::Running(session) => {
                        session.pass(&value, Some(&mut self.saved))?
                    }
                };
                if let Some(start) = start {
                    eprintln!(
                        "ebo_pass_ns {} {}",
                        start.elapsed().as_nanos(),
                        self.started.elapsed().as_nanos()
                    );
                }
                next
            }
            "chatPass" => match &mut self.backend {
                mlx::Backend::Native => self.chat_pass(&value)?,
                mlx::Backend::Running(session) => session.pass(&value, None)?,
            },
            "truncate" => {
                let kept = size(&value)?;
                match &mut self.backend {
                    mlx::Backend::Native => self
                        .checkpoint
                        .as_mut()
                        .ok_or("no checkpoint is open")?
                        .kv
                        .truncate(kept),
                    mlx::Backend::Running(session) => session.truncate(kept)?,
                }
                Value::Null
            }
            "plans" => Value::Record(
                std::mem::take(&mut self.saved.plans)
                    .into_iter()
                    .map(|(name, n)| (name, Value::Integer(n as i64)))
                    .collect(),
            ),
            "saveOutput" => {
                let bytes = Archive::encode(&self.saved.tensors, BTreeMap::new())?;
                fs::File::create_new(word(&value)?)
                    .and_then(|mut f| f.write_all(bytes.as_slice()))
                    .map_err(err)?;
                Value::Null
            }
            "decodeText" => text(self.decode_text(field(&value, "ids")?, flag(&value, "skip")?)?),
            // The text of the tokens, or null while its end is incomplete.
            "settled" => {
                let found = self.decode_text(&value, true)?;
                if found.ends_with('\u{fffd}') {
                    Value::Null
                } else {
                    text(found)
                }
            }
            "after" => {
                let prefix = word(field(&value, "prefix")?)?;
                match word(field(&value, "text")?)?.strip_prefix(prefix) {
                    Some(rest) => text(rest),
                    None => Value::Null,
                }
            }
            // For each text its tokens, and what they decode to.
            "encodeAll" => {
                let tokenizer = self.tokenizer()?;
                let found = items(&value)?.iter().map(|t| {
                    let ids = encode(tokenizer, word(t)?)?;
                    let given = ids.iter().map(|&i| i as u32).collect::<Vec<_>>();
                    let back = tokenizer.decode(&given, false).map_err(err)?;
                    let ids = list(ids.into_iter().map(Value::Integer));
                    Ok(list([ids, text(back)].into_iter()))
                });
                list(found.collect::<Result<Vec<_>>>()?.into_iter())
            }
            "jsonArray" => {
                let values: Vec<Json> = serde_json::from_str(word(&value)?).map_err(err)?;
                list(values.iter().map(|v| text(v.to_string())))
            }
            "tokenArrays" => list(items(&value)?.iter().map(|t| {
                let read = word(t).and_then(|t| serde_json::from_str::<Vec<i64>>(t).map_err(err));
                let (ids, error) = match read {
                    Ok(ids) => (ids, String::new()),
                    Err(error) => (vec![], error),
                };
                record([
                    ("ids", list(ids.into_iter().map(Value::Integer))),
                    ("error", text(error)),
                ])
            })),
            "recordFields" => {
                let Fields(fields) = serde_json::from_str(word(&value)?).map_err(err)?;
                list(fields.into_iter().map(|(name, values)| {
                    let values = list(values.iter().map(|v| text(v.to_string())));
                    list([text(name), values].into_iter())
                }))
            }
            "template" => {
                self.template = Some(Template::open(Path::new(word(&value)?))?);
                Value::Null
            }
            "renderChat" => {
                let template = self.template.as_ref().ok_or("no template")?;
                let messages = items(field(&value, "messages")?)?.iter().map(|m| {
                    let role = word(field(m, "role")?)?;
                    Ok(json!({"role": role, "content": word(field(m, "content")?)?}))
                });
                let messages = messages.collect::<Result<Vec<_>>>()?;
                text(template.render(&messages, flag(&value, "think")?)?)
            }
            "nanos" => {
                let clock = SystemTime::now().duration_since(UNIX_EPOCH);
                Value::Integer(clock.map_or(0, |d| d.as_nanos() as i64 & 0xffff_ffff))
            }
            "micros" => Value::Integer(self.started.elapsed().as_micros() as i64),
            "terminal" => {
                Value::Bool(std::io::stdin().is_terminal() && std::io::stdout().is_terminal())
            }
            // The chosen device and, after a fallback, why.
            "selectDevice" => self.select_backend(&value)?,
            "writeError" => {
                eprint!("{}", word(&value)?);
                Value::Null
            }
            "statistics" => {
                let [tokens, first, steps, time, context, limit] =
                    ["tokens", "first", "steps", "time", "context", "limit"]
                        .map(|name| field(&value, name).and_then(size));
                let first = first? as f64 / 1e6;
                let rate = steps? as f64 / (time? as f64 / 1e6).max(1e-9);
                eprintln!(
                    "[{} tokens, first after {first:.2} s, then {rate:.1} tokens/s, context {}/{}, device {}]",
                    tokens?,
                    context?,
                    limit?,
                    word(field(&value, "device")?)?
                );
                Value::Null
            }
            "checkpointConfig" => {
                let root = Path::new(word(&value)?);
                let config = generate::json_file(&root.join("config.json"))?;
                record([("tied", Value::Bool(config["tie_word_embeddings"] == true))])
            }
            "checkpoint" if matches!(self.backend, mlx::Backend::Running(_)) => Value::Null,
            "checkpoint" => {
                let root = Path::new(word(&value)?);
                let config = generate::json_file(&root.join("config.json"))?;
                let numbers = generate::numeric_config(&config)?;
                self.kv_policy = self
                    .cached_device
                    .map(|d| crate::kv::Policy::model(d == Device::Cpu, &config))
                    .transpose()?;
                let (weights, cache) = generate::weights(root, &config)?;
                #[cfg(unix)]
                let identity = if self.kv_policy.as_ref().is_some_and(|p| p.budget.is_some())
                    && std::env::var_os("EBO_KV_PREFIX_DIR").is_some()
                {
                    Some(crate::kv::prefix::identity(
                        root,
                        &config,
                        &weights,
                        self.program.as_ref().ok_or("no linked decoder")?,
                    )?)
                } else {
                    None
                };
                self.checkpoint = Some(Checkpoint {
                    weights,
                    config: numbers,
                    cache,
                    kv: self
                        .kv_policy
                        .as_ref()
                        .map(crate::kv::Policy::root)
                        .unwrap_or_default(),
                    #[cfg(unix)]
                    identity,
                });
                Value::Null
            }
            "archiveNames" => {
                let archive = Archive::decode(Bytes::snapshot(Path::new(word(&value)?))?)?;
                let tensors = archive.tensors().clone();
                let names = list(tensors.keys().map(|name| text(name.as_str())));
                self.quantized = Some(Quantized { archive, tensors });
                names
            }
            "quantizeRows" => {
                let name = word(field(&value, "name")?)?;
                let rows = matches!(field(&value, "rows")?, Value::Bool(true));
                let held = self.quantized()?;
                let tensor = held.archive.tensors().get(name).ok_or("no such tensor")?;
                let (quantized, scale) = ebo_runtime::program::quantize_rows(tensor, rows)?;
                held.tensors.insert(format!("{name}.scale"), scale);
                held.tensors.insert(name.into(), quantized);
                Value::Null
            }
            "writeQuantized" => {
                let path = word(&value)?;
                let held = self.quantized()?;
                let metadata = held.archive.metadata().clone();
                let bytes = Archive::encode(&held.tensors, metadata)?;
                fs::File::create_new(path)
                    .and_then(|mut file| file.write_all(bytes.as_slice()))
                    .map_err(err)?;
                Value::Integer(bytes.as_slice().len() as i64)
            }
            _ => return self.system.perform(primitive, value),
        })
    }
}
