use crate::app::{call, link};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    time::Duration,
};
type R<T> = Result<T, Box<dyn std::error::Error>>;
const LIMIT: usize = 8 << 20;
fn text(input: impl Read) -> R<String> {
    let mut s = String::new();
    input.take(LIMIT as u64 + 1).read_to_string(&mut s)?;
    if s.len() > LIMIT {
        return Err("resource exceeds 8 MiB".into());
    }
    Ok(s)
}
fn file(path: &str) -> R<fs::File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("expected regular file".into());
    }
    Ok(fs::File::open(path)?)
}
fn http(target: &str) -> R<String> {
    let url = url::Url::parse(target)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("expected HTTP(S) resource without credentials".into());
    }
    let response = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(15))
        .build()
        .get(target)
        .call()?;
    if response.status() != 200 {
        return Err("expected HTTP 200".into());
    }
    text(response.into_reader())
}
fn page(data: &str, selector: &str) -> R<Value> {
    if selector.len() > 256 {
        return Err("selector limit".into());
    }
    let css = scraper::Selector::parse(selector).map_err(|_| "invalid CSS selector")?;
    let html = scraper::Html::parse_document(data);
    let mut values = vec![];
    let mut total = 0;
    for node in html.select(&css) {
        let value = node.text().collect::<String>();
        total += value.len();
        if total > LIMIT || values.len() >= 10000 {
            return Err("page projection limit".into());
        }
        values.push(value)
    }
    Ok(json!(values))
}
fn command(args: &[String]) -> R<()> {
    let [program, input, flag, kind, key, target] = args else {
        return Err("io FILE JSON --grant KIND KEY TARGET".into());
    };
    let p = link(program)?;
    let request = call(&p, "request", vec![serde_json::from_str(input)?])?;
    if flag != "--grant" || request["kind"] != *kind || request["key"] != *key {
        return Err("resource grant mismatch".into());
    }
    let emit = |i: usize, v: Value| -> R<()> {
        let digest = ebo_modules::content_id(&serde_json::to_vec(&v)?);
        let literal = oxrdf::Literal::new_simple_literal;
        let rdf = format!(
            ":: = <urn:ebo:io/>. _:receipt: Observation {{ resource {}; kind {}; ordinal {i}; digest {} }}.",
            literal(key.as_str()),
            literal(kind.as_str()),
            literal(digest.as_str())
        );
        crate::db::parse(&rdf)?;
        let value = call(
            &p,
            "resume",
            vec![
                request["state"].clone(),
                json!({"value":v,"ordinal":i,"digest":digest}),
            ],
        )?;
        println!("{}", json!({"receipt":rdf,"result":value}));
        Ok(())
    };
    if kind == "Lines" {
        let mut stream = BufReader::new(file(target)?);
        for i in 0.. {
            let mut s = String::new();
            let n = (&mut stream).take(1048577).read_line(&mut s)?;
            if n == 0 {
                break;
            }
            if n > 1048576 {
                return Err("line too long".into());
            }
            emit(i, json!(s.trim_end_matches(['\r', '\n'])))?;
        }
        return Ok(());
    }
    let reply = match kind.as_str() {
        "Read" => json!(text(file(target)?)?),
        "Get" => json!(http(target)?),
        "Html" | "Page" => {
            let data = if kind == "Page" {
                http(target)?
            } else {
                text(file(target)?)?
            };
            page(
                &data,
                request["selector"].as_str().ok_or("missing CSS selector")?,
            )?
        }
        "Dataset" => {
            let data = text(file(target)?)?;
            let d = crate::db::parse(&data)?;
            json!({"source":data,"graphs":d.graphs().len(),"quads":d.triple_count()})
        }
        "Create" => {
            let data = request["text"].as_str().ok_or("expected text")?;
            if data.len() > LIMIT {
                return Err("output limit".into());
            }
            let path = std::path::Path::new(target);
            let mut temp = tempfile::NamedTempFile::new_in(
                path.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(std::path::Path::new(".")),
            )?;
            temp.write_all(data.as_bytes())?;
            temp.as_file().sync_all()?;
            temp.persist_noclobber(path)?;
            json!({"created":true,"content":ebo_modules::content_id(data.as_bytes())})
        }
        _ => return Err("unknown resource provider".into()),
    };
    emit(0, reply)
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    command(&args).map(|_| true).map_err(|e| e.to_string())
}
