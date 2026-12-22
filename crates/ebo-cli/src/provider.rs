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
fn http(target: &str, post: Option<&str>) -> R<String> {
    let url = url::Url::parse(target)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("expected HTTP(S) resource without credentials".into());
    }
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(15))
        .build();
    let response = if let Some(body) = post {
        if body.len() > LIMIT {
            return Err("request limit".into());
        }
        agent
            .post(target)
            .set("Content-Type", "text/plain; charset=utf-8")
            .send_string(body)?
    } else {
        agent.get(target).call()?
    };
    if !(200..300).contains(&response.status()) || response.status() == 206 {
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
pub(crate) fn acquire(request: &Value, target: &str) -> R<Value> {
    let kind = request["kind"].as_str().ok_or("missing provider kind")?;
    let reply = match kind {
        "List" => {
            if !fs::symlink_metadata(target)?.is_dir() {
                return Err("expected directory".into());
            }
            let mut names = vec![];
            for e in fs::read_dir(target)? {
                if names.len() == 10000 {
                    return Err("directory limit".into());
                }
                names.push(
                    e?.file_name()
                        .into_string()
                        .map_err(|_| "invalid UTF-8 name")?,
                );
            }
            names.sort();
            json!(names)
        }
        "Bytes" => {
            let mut bytes = vec![];
            file(target)?.take(1048577).read_to_end(&mut bytes)?;
            if bytes.len() > 1048576 {
                return Err("binary limit".into());
            }
            json!(bytes)
        }
        "Post" => json!(http(
            target,
            Some(request["text"].as_str().ok_or("missing post body")?)
        )?),
        "Read" => json!(text(file(target)?)?),
        "Get" => json!(http(target, None)?),
        "Html" | "Page" => {
            let data = if kind == "Page" {
                http(target, None)?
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
    Ok(reply)
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    command(&args).map(|_| true).map_err(|e| e.to_string())
}

fn command(args: &[String]) -> R<()> {
    let [program, input, mut_args @ ..] = args else {
        return Err("io FILE JSON [grants]".into());
    };
    let mut args = mut_args;
    let mut grants = std::collections::BTreeMap::new();
    let mut out = None;
    let mut replay = None;
    while !args.is_empty() {
        match args {
            [flag, kind, key, target, tail @ ..] if flag == "--grant" => {
                if grants
                    .insert((kind.as_str(), key.as_str()), target)
                    .is_some()
                {
                    return Err("duplicate grant".into());
                }
                args = tail
            }
            [flag, path] if flag == "--record" => {
                out = Some(fs::File::create_new(path)?);
                break;
            }
            [flag, path] if flag == "--replay" && grants.is_empty() => {
                replay = Some(BufReader::new(file(path)?));
                break;
            }
            _ => return Err("invalid provider arguments".into()),
        }
    }
    let p = link(program)?;
    let mut request = call(&p, "request", vec![serde_json::from_str(input)?])?;
    let program = p
        .modules()
        .iter()
        .map(|m| m.digest.clone())
        .collect::<Vec<_>>();
    let mut lines = None;
    for i in 0usize.. {
        let kind = request["kind"].as_str().ok_or("missing kind")?;
        let key = request["key"].as_str().ok_or("missing resource key")?;
        if kind != "Lines" && i >= 64 {
            return Err("request depth limit".into());
        }
        let (v, eof) = if let Some(log) = replay.as_mut() {
            let mut line = String::new();
            if log.take(64 << 20).read_line(&mut line)? == 0 {
                return Err("truncated receipt log".into());
            }
            let row: Value = serde_json::from_str(&line)?;
            if row["program"] != json!(program)
                || row["request"] != request
                || row["ordinal"] != i
                || row["digest"] != ebo_modules::content_id(&serde_json::to_vec(&row["value"])?)
            {
                return Err("receipt mismatch".into());
            }
            (
                row["value"].clone(),
                row["eof"].as_bool().ok_or("missing stream marker")?,
            )
        } else {
            let target = *grants.get(&(kind, key)).ok_or("resource grant mismatch")?;
            if kind == "Lines" {
                if lines.is_none() {
                    lines = Some(BufReader::new(file(target)?))
                }
                let mut s = String::new();
                let n = lines.as_mut().unwrap().take(1048577).read_line(&mut s)?;
                if n > 1048576 {
                    return Err("line too long".into());
                }
                (json!(s.trim_end_matches(['\r', '\n'])), n == 0)
            } else {
                (acquire(&request, target)?, false)
            }
        };
        let digest = ebo_modules::content_id(&serde_json::to_vec(&v)?);
        if let Some(log) = out.as_mut() {
            writeln!(
                log,
                "{}",
                json!({"request":request,"value":v,"digest":digest,"ordinal":i,"program":program,"eof":eof})
            )?;
            log.sync_data()?;
        }
        if eof {
            if kind != "Lines" || v != "" {
                return Err("invalid stream end".into());
            }
            break;
        }
        let lit = oxrdf::Literal::new_simple_literal;
        let rdf = format!(
            ":: = <urn:ebo:io/>. _:receipt: Observation {{ resource {}; kind {}; ordinal {i}; digest {} }}.",
            lit(key),
            lit(kind),
            lit(digest.as_str())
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
        if kind == "Lines" {
            continue;
        }
        if value["tag"] != "Request" {
            break;
        }
        request = value;
    }
    if let Some(mut log) = replay
        && !log.fill_buf()?.is_empty()
    {
        return Err("trailing receipt rows".into());
    }
    Ok(())
}
