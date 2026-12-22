//! Single-writer versioned Ebo sources and four current quad indexes.
use ebo_data::Dataset;
use redb::ReadableDatabase;
use redb::{Database, ReadableTable, TableDefinition};
use serde_json::json;
use std::{collections::BTreeSet, fs};
type R<T> = Result<T, Box<dyn std::error::Error>>;
const SOURCES: TableDefinition<u64, &str> = TableDefinition::new("ebo.source.1");
const QUADS: TableDefinition<&str, ()> = TableDefinition::new("ebo.quad.1");
pub fn parse(text: &str) -> R<Dataset> {
    Dataset::parse(text).map_err(|e| e.message.into())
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
    Ok((rev, t.get(rev)?.ok_or("unknown revision")?.value().into()))
}
fn commit(file: &str, base: u64, source: String) -> R<()> {
    let data = parse(&source)?;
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
    tx.commit()?;
    println!(
        "{}",
        json!({"revision":next,"added":wanted.len()/4,"removed":removed.len()/4,"graphs":data.graphs().len(),"quads":data.triple_count()})
    );
    Ok(())
}
fn command(args: &[String]) -> R<()> {
    match args {
        [op, file, base, src] if op == "commit" => {
            commit(file, base.parse()?, fs::read_to_string(src)?)?
        }
        [op, file, rev] if op == "show" => print!("{}", snapshot(file, rev)?.1),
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
            return Err("db commit FILE BASE DATA | show FILE REV | find FILE s|p|o|g TERM".into());
        }
    }
    Ok(())
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    command(&args).map(|_| true).map_err(|e| e.to_string())
}
