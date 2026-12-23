//! Interactive conversation with a local checkpoint. The forward pass and the
//! token choice are Ebo expressions, as in `generate`. The host renders the
//! checkpoint's own chat template and keeps one KV cache across turns.
use super::choices::Cursor;
use super::*;
use ebo_runtime::program::KvCache;
use std::{
    io::{BufRead, IsTerminal},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokenizers::Tokenizer;

const DENSE: &str = include_str!("../../../../examples/transformers/qwen3-cached.ebo");
const PACKED: &str = include_str!("../../../../examples/transformers/qwen3-affine.ebo");
/// Prompt tokens per prefill pass. This bounds activations, not the context.
const CHUNK: usize = 64;

struct Options {
    program: Option<String>,
    metal: bool,
    system: Option<String>,
    think: bool,
    max_tokens: usize,
    context: usize,
    temp: f32,
    k: i64,
    p: f32,
    seed: i64,
    stats: bool,
    choices: Option<(Form, String)>,
}
impl Options {
    /// Sampling defaults come from the checkpoint's generation_config.json.
    fn parse(args: &[String], defaults: &Json) -> Result<Self> {
        let sample = defaults["do_sample"] == true;
        let number =
            |key: &str, other: f64| defaults[key].as_f64().filter(|_| sample).unwrap_or(other);
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64 & 0xffff_ffff);
        let mut o = Self {
            program: None,
            metal: cfg!(target_os = "macos"),
            system: None,
            think: false,
            max_tokens: 1024,
            context: 4096,
            temp: number("temperature", if sample { 1. } else { 0. }) as f32,
            k: number("top_k", 0.) as i64,
            p: number("top_p", 1.) as f32,
            seed: clock,
            stats: false,
            choices: None,
        };
        let mut seen = BTreeSet::new();
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            if !seen.insert(flag) {
                return Err(format!("duplicate {flag}"));
            }
            match flag.as_str() {
                "--think" => o.think = true,
                "--stats" => o.stats = true,
                _ => {
                    let value = args.next().ok_or(crate::USAGE)?;
                    let bad = |_| format!("bad {flag}");
                    match flag.as_str() {
                        "--program" => o.program = Some(value.clone()),
                        "--choices" | "--record" => {
                            if o.choices.replace((Form::of(flag), value.clone())).is_some() {
                                return Err("--choices and --record exclude each other".into());
                            }
                        }
                        "--system" => o.system = Some(value.clone()),
                        "--device" => {
                            o.metal = match value.as_str() {
                                "metal" => true,
                                "cpu" => false,
                                _ => return Err("expected cpu or metal".into()),
                            }
                        }
                        "--max-tokens" => o.max_tokens = value.parse().map_err(bad)?,
                        "--context" => o.context = value.parse().map_err(bad)?,
                        "--top-k" => o.k = value.parse().map_err(bad)?,
                        "--seed" => o.seed = value.parse().map_err(bad)?,
                        "--temperature" => {
                            o.temp = value.parse().map_err(|_| "bad --temperature")?
                        }
                        "--top-p" => o.p = value.parse().map_err(|_| "bad --top-p")?,
                        _ => return Err(crate::USAGE.into()),
                    }
                }
            }
        }
        if !o.temp.is_finite() || o.temp < 0. || o.k < 0 || !(o.p > 0. && o.p <= 1.) || o.seed < 0 {
            return Err("invalid sampling parameters".into());
        }
        if o.max_tokens == 0 || !(2..=65536).contains(&o.context) {
            return Err("expected --max-tokens above 0 and --context between 2 and 65536".into());
        }
        if let (true, Some((form, _))) = (o.think, &o.choices) {
            return Err(format!(
                "{} restricts the whole reply and cannot follow --think",
                form.flag()
            ));
        }
        Ok(o)
    }
}

struct Decoder<'m> {
    model: &'m Program,
    weights: Value,
    files: ModelCache,
    config: Value,
    vocab: i64,
    options: Options,
    // Exactly the tokens whose keys and values are in the cache.
    fed: Vec<i64>,
    kv: KvCache,
    draws: i64,
    // Reply tokens that the constraint supplied without a prediction.
    unread: Vec<i64>,
    choices: Option<&'m Choices>,
    cursor: Option<Cursor<'m>>,
}
impl Decoder<'_> {
    /// Extend the cache. Only a pass that predicts evaluates the vocabulary
    /// projection, so a long prompt never materializes its full logits.
    fn pass(&mut self, tokens: &[i64], predict: bool) -> Result<Option<i64>> {
        let real = |x: f32| {
            Float::new(Precision::Float32, x.into())
                .map(Value::Float)
                .map_err(|_| "bad sampler".to_string())
        };
        let mut inputs = BTreeMap::from([
            ("position".into(), Value::Integer(self.fed.len() as i64)),
            ("weights".into(), self.weights.clone()),
            ("config".into(), self.config.clone()),
            ("tokens".into(), integers(tokens)),
            ("eboTemp".into(), real(self.options.temp)?),
            ("eboP".into(), real(self.options.p)?),
            ("eboK".into(), Value::Integer(self.options.k)),
            (
                "eboSeed".into(),
                Value::Integer(self.options.seed.wrapping_add(self.draws) & i64::MAX),
            ),
        ]);
        if let Some(cursor) = &self.cursor {
            inputs.insert("eboAllowed".into(), integers(&cursor.allowed()));
        }
        let mut deny = |_: &str, _: &str| Err("chat cannot load graphs".to_owned());
        let mut engine = Engine::inference(self.model, &mut deny, inputs);
        engine.use_model_cache(&self.files);
        if self.options.metal {
            engine.enable_dense_metal()?;
        }
        engine.begin_decode(std::mem::take(&mut self.kv), tokens.len());
        let hidden = self.model.module(0).locals.contains_key("hidden");
        let name = match (predict, hidden) {
            (true, _) => "eboNextId",
            (false, true) => "hidden",
            (false, false) => "logits",
        };
        let value = engine.select(name).map_err(|e| e.to_string())?;
        self.kv = engine.finish_decode()?;
        self.fed.extend(tokens);
        if !predict {
            return Ok(None);
        }
        self.draws += 1;
        match value {
            Value::Integer(id) if (0..self.vocab).contains(&id) => {
                if let Some(cursor) = &mut self.cursor {
                    cursor.advance(id)?;
                }
                Ok(Some(id))
            }
            _ => Err("expected a token ID inside the vocabulary".into()),
        }
    }
    /// Keep the cached prefix shared with the new prompt, then prefill the rest.
    /// Templates may rewrite earlier turns, for example by dropping reasoning.
    fn prompt(&mut self, tokens: &[i64]) -> Result<i64> {
        let (last, prefix) = tokens.split_last().ok_or("empty prompt")?;
        let keep = self
            .fed
            .iter()
            .zip(prefix)
            .take_while(|(a, b)| a == b)
            .count();
        self.kv.truncate(keep);
        self.fed.truncate(keep);
        self.unread.clear();
        self.cursor = self.choices.map(Choices::start);
        for chunk in prefix[keep..].chunks(CHUNK) {
            self.pass(chunk, false)?;
        }
        self.pass(&[*last], true)?
            .ok_or("missing prediction".into())
    }
    /// The token after `last`. One without an alternative needs no pass.
    fn next(&mut self, last: i64) -> Result<i64> {
        self.unread.push(last);
        if let Some(cursor) = &mut self.cursor
            && let Some(id) = cursor.forced()?
        {
            return Ok(id);
        }
        // Scores for every unread token could exceed the tensor budget.
        let mut tokens = std::mem::take(&mut self.unread);
        let last = tokens.split_off(tokens.len() - 1);
        if !tokens.is_empty() {
            self.pass(&tokens, false)?;
        }
        self.pass(&last, true)?.ok_or("missing prediction".into())
    }
    fn complete(&self) -> bool {
        self.cursor.as_ref().is_some_and(Cursor::finished)
    }
}

/// The longest decoded text whose final character is complete. A character can
/// span several tokens, which decode to U+FFFD until the last one arrives.
fn settled(tokenizer: &Tokenizer, ids: &[u32]) -> Result<Option<String>> {
    let text = tokenizer.decode(ids, true).map_err(|e| e.to_string())?;
    Ok((!text.ends_with('\u{fffd}')).then_some(text))
}

pub fn run(args: Vec<String>) -> Result<bool> {
    let [root, flags @ ..] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let root = Path::new(root);
    let config = json_file(&root.join("config.json"))?;
    let path = root.join("generation_config.json");
    let defaults = if path.try_exists().map_err(|e| e.to_string())? {
        json_file(&path)?
    } else {
        json!({})
    };
    let options = Options::parse(flags, &defaults)?;
    let tokenizer = Tokenizer::from_file(root.join("tokenizer.json")).map_err(|e| e.to_string())?;
    let template = investigate::Template::open(root)?;
    let (label, source) = match (&options.program, config["model_type"].as_str()) {
        (Some(path), _) => (
            path.clone(),
            fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?,
        ),
        (None, Some("qwen3")) if config.get("quantization").is_some() => {
            ("qwen3-affine.ebo".into(), PACKED.into())
        }
        (None, Some("qwen3")) => ("qwen3-cached.ebo".into(), DENSE.into()),
        (None, kind) => {
            return Err(format!(
                "no bundled program for model type {}. Pass --program FILE",
                kind.unwrap_or("unknown")
            ));
        }
    };
    let model = Program::link(
        Source::new(
            label,
            format!(
                "{source}\neboNextId = {}.",
                choices::selection(true, options.choices.is_some())
            ),
        ),
        |_, _| Err("chat accepts only explicitly supplied checkpoint inputs".into()),
    )
    .map_err(|e| e.to_string())?;
    let stops = stop_tokens(&[&config["eos_token_id"], &defaults["eos_token_id"]]);
    let vocab = config["vocab_size"].as_i64().ok_or("missing vocab_size")?;
    let choices = options
        .choices
        .as_ref()
        .map(|(form, text)| Choices::parse(*form, text, Some(&tokenizer), &stops, vocab))
        .transpose()?;
    // Every reply has room for one token, or for any of the choices.
    let need = choices.as_ref().map_or(1, Choices::longest);
    if let Some((form, _)) = &options.choices
        && need > options.max_tokens
    {
        return Err(format!(
            "{} needs --max-tokens {need} to complete every choice",
            form.flag()
        ));
    }
    let limit = config["max_position_embeddings"]
        .as_u64()
        .or(config["n_positions"].as_u64())
        .map_or(options.context, |n| options.context.min(n as usize));
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if terminal {
        eprintln!("Loading {}", root.display());
    }
    let (weights, files) = weights(root, &config)?;
    let mut decoder = Decoder {
        model: &model,
        weights,
        files,
        config: numeric_config(&config)?,
        vocab,
        options,
        fed: vec![],
        kv: KvCache::default(),
        draws: 0,
        unread: vec![],
        choices: choices.as_ref(),
        cursor: None,
    };
    let opening: Vec<Json> = decoder
        .options
        .system
        .iter()
        .map(|text| json!({"role":"system","content":text}))
        .collect();
    let mut messages = opening.clone();
    if terminal {
        eprintln!("Type a message. /reset starts over, /exit or Ctrl-D quits.");
    }
    let mut lines = std::io::stdin().lock().lines();
    loop {
        if terminal {
            eprint!("\n> ");
        }
        let Some(line) = lines.next() else {
            break;
        };
        let line = line.map_err(|e| e.to_string())?;
        match line.trim() {
            "" => continue,
            "/exit" => break,
            "/reset" => {
                messages.clone_from(&opening);
                continue;
            }
            text => messages.push(json!({"role":"user","content":text})),
        }
        let rendered = template.render(&messages, decoder.options.think)?;
        let prompt = investigate::encode(&tokenizer, &rendered)?;
        let least = prompt.len() + need - 1;
        if least >= limit {
            let why =
                format!("the conversation needs {least} tokens and the context holds {limit}");
            if !terminal {
                return Err(why);
            }
            eprintln!("{why}. Use /reset to start over.");
            messages.pop();
            continue;
        }
        let begin = Instant::now();
        let mut next = decoder.prompt(&prompt)?;
        let first = begin.elapsed().as_secs_f64();
        let mut reply: Vec<u32> = vec![];
        let mut shown = String::new();
        let room = decoder.options.max_tokens.min(limit - prompt.len());
        let begin = Instant::now();
        let mut steps = 0;
        while !stops.contains(&next) {
            reply.push(u32::try_from(next).map_err(|_| "invalid tokenizer ID")?);
            if let Some(text) = settled(&tokenizer, &reply)? {
                if let Some(new) = text.strip_prefix(shown.as_str()) {
                    crate::write_stdout(new)?;
                    std::io::stdout().flush().map_err(|e| e.to_string())?;
                }
                shown = text;
            }
            if reply.len() == room || decoder.complete() {
                break;
            }
            next = decoder.next(next)?;
            steps += 1;
        }
        crate::write_stdout("\n")?;
        if let Some(cursor) = &decoder.cursor {
            let ids: Vec<_> = reply.iter().copied().map(i64::from).collect();
            cursor.result(Some(&tokenizer), &ids)?;
        }
        if terminal || decoder.options.stats {
            let rate = f64::from(steps) / begin.elapsed().as_secs_f64().max(1e-9);
            eprintln!(
                "[{} tokens, first after {first:.2} s, then {rate:.1} tokens/s, context {}/{limit}]",
                reply.len(),
                decoder.fed.len()
            );
        }
        messages.push(json!({"role":"assistant","content":shown}));
    }
    Ok(true)
}
