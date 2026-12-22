use super::*;
use tokenizers::Tokenizer;

fn document(path: &Path) -> Result<(String, Vec<String>)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take((64 << 20) + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > 64 << 20 {
        return Err("document exceeds 64 MiB".into());
    }
    let text = || std::str::from_utf8(&bytes).map_err(|e| e.to_string());
    let pages = match path.extension().and_then(|s| s.to_str()) {
        Some("pdf") => {
            let count = pdf_extract::Document::load_mem(&bytes)
                .map_err(|e| e.to_string())?
                .get_pages()
                .len();
            let result =
                pdf_extract::extract_text_from_mem_by_pages(&bytes).map_err(|e| e.to_string())?;
            if result.len() != count {
                return Err("partial PDF extraction".into());
            }
            result
        }
        Some("html" | "htm") => {
            let html = scraper::Html::parse_document(text()?);
            let selector = scraper::Selector::parse("p,li,h1,h2,h3,td").unwrap();
            vec![
                html.select(&selector)
                    .flat_map(|e| e.text())
                    .collect::<Vec<_>>()
                    .join(" "),
            ]
        }
        Some("json") => {
            fn flatten(j: &Json, out: &mut Vec<String>) {
                match j {
                    Json::Object(m) => {
                        for (k, v) in m {
                            out.push(k.clone());
                            flatten(v, out)
                        }
                    }
                    Json::Array(a) => {
                        for v in a {
                            flatten(v, out)
                        }
                    }
                    Json::String(s) => out.push(s.clone()),
                    v => out.push(v.to_string()),
                }
            }
            let mut parts = vec![];
            flatten(
                &serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
                &mut parts,
            );
            vec![parts.join(" ")]
        }
        Some("txt" | "md") => vec![text()?.to_owned()],
        _ => return Err("expected pdf/html/json/txt/md".into()),
    };
    if pages.iter().all(|p| p.trim().is_empty()) {
        return Err("no extractable text".into());
    }
    Ok((Bytes::from(bytes).sha256(), pages))
}
/// The checkpoint's own Jinja chat template with its special tokens.
pub(super) struct Template {
    source: String,
    config: Json,
}
impl Template {
    pub(super) fn open(root: &Path) -> Result<Self> {
        let config = json_file(&root.join("tokenizer_config.json"))?;
        let source = config["chat_template"]
            .as_str()
            .ok_or("missing chat_template")?
            .to_owned();
        Ok(Self { source, config })
    }
    /// Render the conversation so far and open the next assistant turn.
    pub(super) fn render(&self, messages: &[Json], think: bool) -> Result<String> {
        let mut env = minijinja::Environment::new();
        env.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
        env.render_str(
            &self.source,
            minijinja::context! {
                messages, add_generation_prompt => true, enable_thinking => think,
                bos_token => self.config["bos_token"], eos_token => self.config["eos_token"]
            },
        )
        .map_err(|e| e.to_string())
    }
}
fn prompt(root: &Path, msg: &str) -> Result<String> {
    Template::open(root)?.render(&[json!({"role":"user","content":msg})], false)
}
pub(super) fn encode(tok: &Tokenizer, s: &str) -> Result<Vec<i64>> {
    Ok(tok
        .encode(s, false)
        .map_err(|e| e.to_string())?
        .get_ids()
        .iter()
        .map(|&v| v.into())
        .collect())
}
pub fn run(cmd: &str, mut args: Vec<String>) -> Result<bool> {
    let chat = args.last().is_some_and(|v| v == "--chat") && cmd == "tokenize" && args.len() == 3;
    let metal =
        args.last().is_some_and(|v| v == "--metal") && cmd == "investigate" && args.len() == 5;
    if chat || metal {
        args.pop();
    }
    let tokenizer = |dir: &str| {
        Tokenizer::from_file(Path::new(dir).join("tokenizer.json")).map_err(|e| e.to_string())
    };
    let result = match (cmd, args.as_slice()) {
        ("document", [path]) => {
            let (hash, pages) = document(Path::new(path))?;
            json!({"sha256":hash,"pages":pages})
        }
        ("tokenize", [root, msg]) => {
            let rendered = if chat {
                prompt(Path::new(root), msg)?
            } else {
                msg.clone()
            };
            json!({"text":rendered,"ids":encode(&tokenizer(root)?,&rendered)?})
        }
        ("investigate", [policy, root, path, question]) => investigate(
            policy,
            Path::new(root),
            Path::new(path),
            question,
            metal,
            tokenizer(root)?,
        )?,
        _ => return Err(crate::USAGE.into()),
    };
    println!("{result}");
    Ok(true)
}
const DECODER: &str = include_str!("../../../../examples/transformers/qwen3-affine.ebo");
fn integers(xs: impl IntoIterator<Item = i64>) -> Value {
    Value::List(xs.into_iter().map(Value::Integer).collect())
}
fn choose(engine: &mut Engine<'_>, name: &str, n: usize) -> Result<usize> {
    let Value::Integer(i) = engine.select(name).map_err(|e| e.to_string())? else {
        return Err(format!("{name} must return an integer"));
    };
    usize::try_from(i)
        .ok()
        .filter(|&i| i < n)
        .ok_or_else(|| format!("{name} outside candidate set"))
}
struct Passage<'a> {
    page: usize,
    start: usize,
    text: &'a str,
    hits: Vec<i64>,
}
fn acquire(p: &Program, pages: &[String], question: &str) -> Result<Vec<Json>> {
    let terms = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .map(str::to_lowercase)
            .collect::<BTreeSet<_>>()
    };
    let keys = terms(question);
    if !(1..=64).contains(&keys.len()) {
        return Err("expected 1..64 distinct query terms of length >=3".into());
    }
    let mut pool = vec![];
    for (page, s) in pages.iter().enumerate() {
        let words = s.split_whitespace().collect::<Vec<_>>();
        for start in (0..words.len()).step_by(72) {
            let first = words[start].as_ptr() as usize - s.as_ptr() as usize;
            let last = words[(start + 143).min(words.len() - 1)];
            let end = last.as_ptr() as usize - s.as_ptr() as usize + last.len();
            let text = &s[first..end];
            let found = terms(text);
            if !keys.is_disjoint(&found) {
                pool.push(Passage {
                    page,
                    start: first,
                    text,
                    hits: keys.iter().map(|k| i64::from(found.contains(k))).collect(),
                });
                if pool.len() > 8192 {
                    return Err("too many matching windows".into());
                }
            }
            if start + 144 >= words.len() {
                break;
            }
        }
    }
    let mut opened = vec![];
    for _ in 0..3 {
        if pool.is_empty() {
            break;
        }
        let inputs = BTreeMap::from([
            (
                "matchesByTerm".into(),
                integers(pool.iter().flat_map(|r| r.hits.iter().copied())),
            ),
            (
                "frequency".into(),
                integers((0..keys.len()).map(|i| pool.iter().map(|r| r.hits[i]).sum::<i64>())),
            ),
            ("windows".into(), Value::Integer(pool.len() as i64)),
        ]);
        let mut deny = |_: &str, _: &str| Err("no graph access".to_string());
        let mut engine = Engine::inference(p, &mut deny, inputs);
        let index = choose(&mut engine, "acquire", pool.len())?;
        let r = &pool[index];
        let page = r.page;
        // Include the preceding stride so the selected fragment retains its rule.
        let s = &pages[page];
        let start = s[..r.start]
            .split_whitespace()
            .rev()
            .take(72)
            .last()
            .map_or(r.start, |word| word.as_ptr() as usize - s.as_ptr() as usize);
        let end = r.start + r.text.len();
        let mut item = json!({"page":page+1,"start":start,"end":end,"text":&s[start..end]});
        if page > 0 && s[..start].trim().is_empty() {
            let prev = &pages[page - 1];
            if let Some(first) = prev.split_whitespace().rev().take(32).last() {
                let offset = first.as_ptr() as usize - prev.as_ptr() as usize;
                item["lead"] =
                    json!({"page":page,"start":offset,"end":prev.len(),"text":&prev[offset..]});
            }
        }
        opened.push(item);
        pool.retain(|r| r.page != page);
    }
    Ok(opened)
}
fn investigate(
    policy: &str,
    root: &Path,
    path: &Path,
    question: &str,
    metal: bool,
    tok: Tokenizer,
) -> Result<Json> {
    let (hash, pages) = document(path)?;
    let source = fs::read_to_string(policy).map_err(|e| e.to_string())?;
    let p = Program::link(
        Source::new(policy, format!("{DECODER}\n{source}")),
        |_, _| Err("local policy only".into()),
    )
    .map_err(|e| e.to_string())?;
    let opened = acquire(&p, &pages, question)?;
    if opened.is_empty() {
        return Ok(
            json!({"sha256":hash,"opened":[],"evidence":null,"reason":"no matching windows"}),
        );
    }
    let mut msg = format!(
        "Identify the governing provision. Reject incidental mentions under a different rule. Which passage directly answers this question? {question}\n"
    );
    let mut ids = vec![];
    for (i, r) in opened.iter().enumerate() {
        let label = ["A", "B", "C"][i];
        msg.push_str(&format!(
            "{label}: {}\n",
            format!(
                "{} {}",
                r["lead"]["text"].as_str().unwrap_or(""),
                r["text"].as_str().unwrap()
            )
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
        ));
        ids.push(label);
    }
    msg.push_str("Reply with only the passage letter, or X if none answers.");
    ids.push("X");
    let actions = ids
        .iter()
        .map(|label| match encode(&tok, label)?.as_slice() {
            [id] => Ok(*id),
            _ => Err("expected single-token labels".to_owned()),
        })
        .collect::<Result<Vec<_>>>()?;
    if actions.iter().collect::<BTreeSet<_>>().len() != actions.len() {
        return Err("action labels must have distinct token IDs".into());
    }
    let tokens = encode(&tok, &prompt(root, &msg)?)?;
    if !(1..=1024).contains(&tokens.len()) {
        return Err("expected 1..1024 prompt tokens".into());
    }
    let config = json_file(&root.join("config.json"))?;
    if config["tie_word_embeddings"] != true {
        return Err("requires tied embeddings".into());
    }
    let cfg = numeric_config(&config)?;
    let (w, cache) = weights(root, &config)?;
    let mut kv = ebo_runtime::program::KvCache::default();
    let mut deny = |_: &str, _: &str| Err("no graph access".to_owned());
    for (i, chunk) in tokens.chunks(32).enumerate() {
        let inputs = BTreeMap::from([
            ("position".into(), Value::Integer((i * 32) as i64)),
            ("weights".into(), w.clone()),
            ("config".into(), cfg.clone()),
            ("tokens".into(), integers(chunk.iter().copied())),
            ("actionIds".into(), integers(actions.iter().copied())),
        ]);
        let mut e = Engine::inference(&p, &mut deny, inputs);
        e.use_model_cache(&cache);
        e.set_fusion(true);
        if metal {
            e.enable_dense_metal()?;
        }
        e.begin_decode(kv, chunk.len());
        if i * 32 + chunk.len() == tokens.len() {
            let a = choose(&mut e, "choice", ids.len())?;
            e.finish_decode()?;
            return Ok(
                json!({"sha256":hash,"question":question,"opened":opened,"promptTokens":tokens.len(),"choice":ids[a],"evidence":opened.get(a),"metalRequested":metal}),
            );
        }
        e.select("hidden").map_err(|e| e.to_string())?;
        kv = e.finish_decode()?;
    }
    Err("empty prompt".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_formats_and_empty_text() {
        let d = tempfile::tempdir().unwrap();
        for (file, body, expected) in [
            (
                "a.html",
                "<script>bad()</script><p>Hello &amp; world</p>",
                "Hello & world",
            ),
            ("a.json", r#"{"key":["value",2]}"#, "key value 2"),
            ("a.txt", "évidence", "évidence"),
        ] {
            let p = d.path().join(file);
            fs::write(&p, body).unwrap();
            let (hash, pages) = document(&p).unwrap();
            assert_eq!(hash.len(), 64);
            assert_eq!(pages, [expected]);
            fs::write(&p, "").unwrap();
            assert!(document(&p).is_err());
        }
    }
    #[test]
    fn acquisition_is_keyed_by_page_and_offsets_are_bytes() {
        let src = include_str!("../../../../integration/investigation/apprentice.ebo");
        let p = Program::link(
            Source::new("case.ebo", format!("{DECODER}\n{src}")),
            |_, _| unreachable!(),
        )
        .unwrap();
        let pages = vec![
            "area".into(),
            "  Étage porch area".into(),
            "porch".into(),
            "other".into(),
        ];
        let rows = acquire(&p, &pages, "porch area").unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["page"], 2);
        assert_eq!(rows[0]["start"], 2);
        assert_eq!(rows[0]["end"], pages[1].len());
        assert_eq!(rows[1]["page"], 1);
        assert!(acquire(&p, &pages, "absent").unwrap().is_empty());
    }
    #[test]
    fn preceding_clause_survives_window_and_page_boundaries() {
        let src = include_str!("../../../../integration/investigation/apprentice.ebo");
        let p = Program::link(
            Source::new("case.ebo", format!("{DECODER}\n{src}")),
            |_, _| unreachable!(),
        )
        .unwrap();
        let pages = vec![
            "Section heading".into(),
            format!("Requirement {} subject", "filler ".repeat(150)),
        ];
        let rows = acquire(&p, &pages, "subject").unwrap();
        assert_eq!(rows[0]["text"], pages[1]);
        assert_eq!(rows[0]["lead"]["text"], pages[0]);
        assert_eq!(rows[0]["lead"]["page"], 1);
    }
    #[test]
    fn local_chat_template() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("tokenizer_config.json"),r#"{"chat_template":"{% if messages[0].content.startswith('x') and add_generation_prompt and not enable_thinking %}answer{% endif %}"}"#).unwrap();
        assert_eq!(prompt(d.path(), "xyz").unwrap(), "answer");
    }
}
