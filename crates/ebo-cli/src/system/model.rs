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
use ebo_runtime::{
    lang::{Host, Tool},
    program::{Engine, KvCache, Value, weights::ModelCache},
};
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, fs, io::Write, path::Path};
use tokenizers::Tokenizer;

/// The decoder that a policy of `investigate` is added to.
const DECODER: &str = include_str!("../../../../examples/transformers/qwen3-affine.ebo");

pub fn run(op: &str, args: &[String]) -> Result<bool> {
    let arguments = vec![text(op), list(args.iter().map(|a| text(a.as_str())))];
    Tool::named("model").run("start", arguments, &mut Model::default())?;
    Ok(true)
}

struct Checkpoint {
    weights: Value,
    config: Value,
    cache: ModelCache,
    kv: KvCache,
}

struct Quantized {
    archive: Archive,
    tensors: BTreeMap<String, Tensor>,
}

#[derive(Default)]
struct Model {
    tokenizer: Option<Tokenizer>,
    policy: Option<Program>,
    checkpoint: Option<Checkpoint>,
    quantized: Option<Quantized>,
    system: System,
}

impl Model {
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
            "checkpointConfig" => {
                let root = Path::new(word(&value)?);
                let config = generate::json_file(&root.join("config.json"))?;
                record([("tied", Value::Bool(config["tie_word_embeddings"] == true))])
            }
            "checkpoint" => {
                let root = Path::new(word(&value)?);
                let config = generate::json_file(&root.join("config.json"))?;
                let numbers = generate::numeric_config(&config)?;
                let (weights, cache) = generate::weights(root, &config)?;
                self.checkpoint = Some(Checkpoint {
                    weights,
                    config: numbers,
                    cache,
                    kv: KvCache::default(),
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
