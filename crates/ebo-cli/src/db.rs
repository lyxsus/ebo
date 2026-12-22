//! Single-writer versioned Ebo sources and four current quad indexes.
use ebo_data::Dataset;
use redb::ReadableDatabase;
use redb::{Database, ReadableTable, TableDefinition};
use serde_json::json;
use std::{collections::BTreeSet, fs};
type R<T> = Result<T, Box<dyn std::error::Error>>;
const SOURCES: TableDefinition<u64, &str> = TableDefinition::new("ebo.source.1");
const QUADS: TableDefinition<&str, ()> = TableDefinition::new("ebo.quad.1");
const DIRTY: TableDefinition<&str, u64> = TableDefinition::new("ebo.prefix.revision.1");

// Empty key is the last revision without continuous edit tracking.
fn mark<'a>(
    tx: &redb::WriteTransaction,
    base: u64,
    changes: impl Iterator<Item = &'a String>,
) -> R<()> {
    let mut stamps = tx.open_table(DIRTY)?;
    if stamps.get("head")?.map(|v| v.value()) != Some(base) {
        stamps.insert("", base)?;
    }
    for key in changes {
        let end = key[2..].find('\0').ok_or("missing term")? + 3;
        stamps.insert(&key[..end], base + 1)?;
    }
    stamps.insert("head", base + 1)?;
    Ok(())
}
pub fn parse(text: &str) -> R<Dataset> {
    Dataset::parse(text).map_err(|e| e.message.into())
}
pub fn head(file: &str) -> R<u64> {
    let db = Database::open(file)?;
    let tx = db.begin_read()?;
    let table = tx.open_table(SOURCES)?;
    Ok(table.last()?.ok_or("empty database")?.0.value())
}
pub fn snapshot(file: &str, revision: &str) -> R<(u64, String)> {
    let db = Database::open(file)?;
    let tx = db.begin_read()?;
    let t = tx.open_table(SOURCES)?;
    let rev = if revision == "head" {
        t.last()?.ok_or("empty database")?.0.value()
    } else {
        revision.parse()?
    };
    let mut cursor = rev;
    let mut edits = vec![];
    let base = loop {
        let row = t.get(cursor)?.ok_or("unknown revision")?;
        if let Some(delta) = row.value().strip_prefix("\0patch:") {
            edits.push(serde_json::from_str::<[String; 2]>(delta)?);
            cursor = cursor.checked_sub(1).ok_or("invalid history")?;
        } else {
            break row.value().to_owned();
        }
    };
    if edits.is_empty() {
        return Ok((rev, base));
    }
    let mut data = parse(&base)?;
    for [del, add] in edits.into_iter().rev() {
        let remove = parse(&del)?;
        for (name, graph) in remove.graphs() {
            if graph.triples().len() > 0 {
                data = data
                    .difference_at(name, &remove.select(name).unwrap())
                    .ok_or("missing graph")?;
            }
        }
        data = data.merge(&parse(&add)?);
    }
    Ok((rev, data.to_ebo()))
}
fn keys(data: &Dataset) -> R<BTreeSet<String>> {
    let mut wanted = BTreeSet::new();
    for (g, graph) in data.graphs() {
        for t in graph.triples() {
            let mut parts = [
                t.subject.to_string(),
                t.predicate.to_string(),
                t.object.to_string(),
                g.to_string(),
            ];
            for axis in ["s", "p", "o", "g"] {
                let key = format!("{axis}\0{}", parts.join("\0"));
                if key.len() > 65536 {
                    return Err("indexed quad exceeds 64 KiB".into());
                }
                wanted.insert(key);
                parts.rotate_left(1);
            }
        }
    }
    Ok(wanted)
}
fn patch(file: &str, base: u64, del: String, add: String) -> R<()> {
    println!("{}", apply_patch(file, base, del, add)?);
    Ok(())
}
pub fn apply_patch(file: &str, base: u64, del: String, add: String) -> R<serde_json::Value> {
    apply_once(file, base, del, add, None)
}
const LOG: TableDefinition<&str, &str> = TableDefinition::new("ebo.requests.1");

pub fn refuse(
    file: &str,
    base: u64,
    id: &str,
    key: &str,
    response: &serde_json::Value,
) -> R<serde_json::Value> {
    let db = Database::open(file)?;
    let tx = db.begin_write()?;
    {
        let mut log = tx.open_table(LOG)?;
        if let Some(raw) = log.get(id)? {
            let (prior, reply): (String, serde_json::Value) = serde_json::from_str(raw.value())?;
            if prior != key {
                return Err("request identity conflict".into());
            }
            return Ok(reply);
        }
        if tx
            .open_table(SOURCES)?
            .last()?
            .ok_or("empty database")?
            .0
            .value()
            != base
        {
            return Err("stale revision".into());
        }
        let raw = serde_json::to_string(&(key, response))?;
        log.insert(id, raw.as_str())?;
    }
    tx.commit()?;
    Ok(response.clone())
}
pub fn apply_once(
    file: &str,
    base: u64,
    del: String,
    add: String,
    intent: Option<(&str, &str)>,
) -> R<serde_json::Value> {
    let remove = parse(&del)?;
    if remove.blank_count() != 0 {
        return Err("cannot delete by external blank label".into());
    }
    let minus = keys(&remove)?;
    let plus = keys(&parse(&add)?)?;
    if !minus.is_disjoint(&plus) {
        return Err("overlapping delete and insert".into());
    }
    let db = Database::open(file)?;
    let tx = db.begin_write()?;
    let next = base.checked_add(1).ok_or("revision overflow")?;
    if let Some((id, body)) = intent {
        let log = tx.open_table(LOG)?;
        if let Some(raw) = log.get(id)? {
            let (prior, receipt): (String, serde_json::Value) = serde_json::from_str(raw.value())?;
            if prior != body {
                return Err("request identity conflict".into());
            }
            return Ok(receipt);
        }
    }
    mark(&tx, base, minus.iter().chain(&plus))?;
    let mut added = 0;
    {
        let mut history = tx.open_table(SOURCES)?;
        if history.last()?.ok_or("empty database")?.0.value() != base {
            return Err("stale revision".into());
        }
        let mut index = tx.open_table(QUADS)?;
        for key in &minus {
            if index.remove(key.as_str())?.is_none() {
                return Err("missing deletion, patch rolled back".into());
            }
        }
        for key in &plus {
            if index.insert(key.as_str(), ())?.is_none() {
                added += 1;
            }
        }
        let delta = format!("\0patch:{}", serde_json::to_string(&[del, add])?);
        history.insert(next, delta.as_str())?;
    }
    let receipt = json!({"revision":next,"removed":minus.len()/4,"added":added/4,"indexProbes":plus.len()+minus.len()});
    if let Some((id, body)) = intent {
        let mut log = tx.open_table(LOG)?;
        let raw = serde_json::to_string(&(body, &receipt))?;
        log.insert(id, raw.as_str())?;
    }
    tx.commit()?;
    Ok(receipt)
}
pub fn commit(file: &str, base: u64, source: String) -> R<()> {
    if source.starts_with("\0patch:") {
        return Err("invalid source".into());
    }
    let data = parse(&source)?;
    let mut wanted = keys(&data)?;
    let db = if base == 0 {
        Database::create(file)?
    } else {
        Database::open(file)?
    };
    let tx = db.begin_write()?;
    let next = base.checked_add(1).ok_or("revision overflow")?;
    let mut removed = vec![];
    {
        let mut history = tx.open_table(SOURCES)?;
        if history.last()?.map_or(0, |r| r.0.value()) != base {
            return Err("stale revision".into());
        }
        history.insert(next, source.as_str())?;
        let mut index = tx.open_table(QUADS)?;
        for kv in index.iter()? {
            let (k, _) = kv?;
            if !wanted.remove(k.value()) {
                removed.push(k.value().to_owned())
            }
        }
        for k in &removed {
            index.remove(k.as_str())?;
        }
        for k in &wanted {
            index.insert(k.as_str(), ())?;
        }
    }
    mark(&tx, base, removed.iter().chain(&wanted))?;
    tx.commit()?;
    println!(
        "{}",
        json!({"revision":next,"added":wanted.len()/4,"removed":removed.len()/4,"graphs":data.graphs().len(),"quads":data.triple_count()})
    );
    Ok(())
}
fn read_data(path: &str) -> R<String> {
    let text = fs::read_to_string(path)?;
    let parsed = ebo_syntax::parse(&text, ebo_syntax::Entry::Dataset);
    if parsed.root().children().any(|n| {
        n.kind() == ebo_syntax::Kind::Namespace && n.first_token().is_some_and(|t| t.text() == "::")
    }) {
        return Ok(text);
    }
    let iri = crate::packages::resource(path)?;
    let data = Dataset::from_parse_at(&parsed, &iri).map_err(|d| d.message)?;
    let durable = data.to_ebo();
    crate::data::warn_file(&durable);
    Ok(durable)
}
/// Print the quads of one revision that hold a term in one position.
pub fn find(data: &Dataset, axis: &str, value: &str) -> R<()> {
    let i = ["s", "p", "o", "g"]
        .iter()
        .position(|a| *a == axis)
        .ok_or("expected s p o or g")?;
    for (g, graph) in data.graphs() {
        for t in graph.triples() {
            let row = [
                t.subject.to_string(),
                t.predicate.to_string(),
                t.object.to_string(),
                g.to_string(),
            ];
            if row[i] == value {
                println!("{}", serde_json::to_string(&row)?);
            }
        }
    }
    Ok(())
}
fn command(args: &[String]) -> R<()> {
    match args {
        [op, file, base, del, add] if op == "patch" => {
            let read = |s: &str| -> R<String> {
                if s == "-" {
                    Ok(String::new())
                } else {
                    read_data(s)
                }
            };
            patch(file, base.parse()?, read(del)?, read(add)?)?
        }
        [op, file, base, rev] if op == "restore" => {
            commit(file, base.parse()?, snapshot(file, rev)?.1)?
        }
        [op, file, axis, value, rev] if op == "find" => {
            find(&parse(&snapshot(file, rev)?.1)?, axis, value)?
        }

        [op, file, base, src] if op == "commit" => commit(file, base.parse()?, read_data(src)?)?,
        [op, file] if op == "show" => print!("{}", snapshot(file, "head")?.1),
        [op, file, rev] if op == "show" => print!("{}", snapshot(file, rev)?.1),
        [op, file] if op == "head" => {
            let (revision, text) = snapshot(file, "head")?;
            let data = parse(&text)?;
            println!(
                "{}",
                json!({"revision":revision,"triples":data.triple_count(),"namedGraphs":data.named_graphs().len()})
            );
        }
        [op, file, axis, value] if op == "find" => {
            let i = ["s", "p", "o", "g"]
                .iter()
                .position(|a| *a == axis)
                .ok_or("expected s p o or g")?;
            let db = Database::open(file)?;
            let read = db.begin_read()?;
            let t = read.open_table(QUADS)?;
            let pre = format!("{axis}\0{value}\0");
            for row in t.range(pre.as_str()..)? {
                let (key, _) = row?;
                let Some(rest) = key.value().strip_prefix(&pre) else {
                    break;
                };
                let mut terms = vec![value.as_str()];
                terms.extend(rest.split('\0'));
                terms.rotate_right(i);
                println!("{}", serde_json::to_string(&terms)?);
            }
        }
        _ => {
            return Err(crate::USAGE.into());
        }
    }
    Ok(())
}
/// One set of commands serves both ways of keeping a graph. A database file
/// indexes the current facts. A journal is a directory of checksummed edits.
/// The path says which one it is, and neither format changes.
pub fn run(args: Vec<String>) -> Result<bool, String> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    if let ["commit", "--journal", dir, base, data] = words.as_slice() {
        if *base != "0" {
            return Err(
                "a journal takes whole data only at base 0. Use ebo db patch to edit it".into(),
            );
        }
        return crate::store::init(dir, data);
    }
    let [op, path, ..] = words.as_slice() else {
        return Err(crate::USAGE.into());
    };
    if std::path::Path::new(path).is_dir() {
        return crate::store::run(&args);
    }
    if matches!(
        *op,
        "read" | "write" | "slice" | "decide" | "follow" | "replay" | "session" | "serve" | "watch"
    ) {
        return crate::application::run(args);
    }
    command(&args).map(|_| true).map_err(|e| e.to_string())
}

/// A slice always contains one complete index prefix at the observed head.
/// A historical precondition can move forward only if that exact set is unchanged.
pub fn slice(file: &str, base: &str, axis: &str, term: &str) -> R<(u64, Dataset)> {
    let (revision, data, clean) = {
        let db = Database::open(file)?;
        let tx = db.begin_read()?;
        let rev = tx
            .open_table(SOURCES)?
            .last()?
            .ok_or("empty database")?
            .0
            .value();
        let index = tx.open_table(QUADS)?;
        let offset = ["s", "p", "o", "g"]
            .iter()
            .position(|s| *s == axis)
            .ok_or("expected s p o or g")?;
        if term.contains('\0') || term.starts_with("_:") {
            return Err("use a ground index term".into());
        }
        let prefix = format!("{axis}\0{term}\0");
        let mut rows = vec![];
        for item in index.range(prefix.as_str()..)? {
            let (k, _) = item?;
            if !k.value().starts_with(&prefix) {
                break;
            }
            let mut parts = k.value()[2..].split('\0').collect::<Vec<_>>();
            if parts.len() != 4 {
                return Err("invalid quad index".into());
            }
            parts.rotate_right(offset);
            let triple: oxrdf::Triple = parts[..3].join(" ").parse()?;
            let graph = if parts[3] == "DEFAULT" {
                oxrdf::GraphName::DefaultGraph
            } else {
                oxrdf::GraphName::NamedNode(parts[3].parse()?)
            };
            rows.push(triple.in_graph(graph));
        }
        let mut clean = false;
        if let Ok(old) = base.parse::<u64>()
            && old > 0
            && old < rev
        {
            match tx.open_table(DIRTY) {
                Ok(t) => {
                    let get = |key: &str| -> R<Option<u64>> { Ok(t.get(key)?.map(|x| x.value())) };
                    clean = get("head")? == Some(rev)
                        && get("")?.is_some_and(|v| v <= old)
                        && get(&prefix)?.unwrap_or(0) <= old;
                }
                Err(redb::TableError::TableDoesNotExist(_)) => (),
                Err(e) => return Err(e.into()),
            }
        }
        (rev, Dataset::from_quads([], rows), clean)
    };
    if data.blank_count() != 0 {
        return Err("use the full dataset for blank-node scope".into());
    }
    if !clean && base != "head" && base.parse::<u64>()? != revision {
        let prior = parse(&snapshot(file, base)?.1)?;
        let prefix = format!("{axis}\0{term}\0");
        let selected = |d: &Dataset| -> R<BTreeSet<String>> {
            Ok(keys(d)?
                .into_iter()
                .filter(|k| k.starts_with(&prefix))
                .collect())
        };
        if selected(&prior)? != selected(&data)? {
            return Err("stale index slice".into());
        }
    }
    Ok((revision, data))
}

pub fn check_slice(source: &str, axis: &str, term: &str) -> R<()> {
    let data = parse(source)?;
    let prefix = format!("{axis}\0{term}\0");
    if data.blank_count() != 0
        || keys(&data)?
            .iter()
            .filter(|s| s.starts_with(&prefix))
            .count()
            != data.triple_count()
    {
        return Err("delta outside the selected ground slice".into());
    }
    Ok(())
}
