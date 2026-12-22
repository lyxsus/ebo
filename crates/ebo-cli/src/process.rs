//! A journal of pure transitions. No authority is stored in the journal.
use crate::app::{call, link};
use ebo_modules::Program;
use redb::{Database, ReadableTable, TableDefinition};
use serde_json::{Value, json};
type R<T> = Result<T, Box<dyn std::error::Error>>;
const LOG: TableDefinition<u64, &str> = TableDefinition::new("ebo.process.1");
fn next(p: &Program, old: &Value, event: &Value) -> R<Value> {
    let a = &old["action"];
    let tag = a["tag"].as_str().unwrap_or("");
    let v = match (tag, event["kind"].as_str().unwrap_or("")) {
        ("", "start") if old.is_null() => call(p, "start", vec![event["input"].clone()])?,
        ("Yield", "step") => call(p, "advance", vec![a["state"].clone()])?,
        ("Ask", "observation")
            if a["type"] == "Observation"
                && a["key"] == event["key"]
                && a["kind"] == event["provider"] =>
        {
            let digest = ebo_modules::content_id(&serde_json::to_vec(&event["input"])?);
            if event["digest"] != digest {
                return Err("observation digest mismatch".into());
            }
            call(
                p,
                "resume",
                vec![a["state"].clone(), event["input"].clone()],
            )?
        }
        ("Ask", "reply") if event["key"] == a["key"] => {
            let v = &event["input"];
            if !matches!(
                (a["type"].as_str(), v),
                (Some("Bool"), Value::Bool(_)) | (Some("String"), Value::String(_))
            ) && !(a["type"] == "Int" && v.is_i64())
            {
                return Err("wrong observation type".into());
            }
            call(p, "resume", vec![a["state"].clone(), v.clone()])?
        }
        ("Yield" | "Ask", "cancel") => json!({"tag":"Cancelled"}),
        _ => return Err("invalid transition".into()),
    };
    match v["tag"].as_str() {
        Some("Yield") if v.get("state").is_some() => (),
        Some("Ask")
            if v["key"].is_string()
                && v.get("state").is_some()
                && matches!(
                    v["type"].as_str(),
                    Some("Bool" | "Int" | "String" | "Observation")
                ) => {}
        Some("Done" | "Failed") if v.get("value").is_some() => (),
        Some("Cancelled") if event["kind"] == "cancel" => (),
        _ => return Err("invalid process action".into()),
    }
    Ok(v)
}
fn operate(p: &Program, path: &str, event: Value, base: Option<u64>) -> R<Value> {
    let start = event["kind"] == "start";
    let db = if start {
        Database::create(path)?
    } else {
        Database::open(path)?
    };
    advance(p, &db, event, base, &mut None)
}
fn advance(
    p: &Program,
    db: &Database,
    mut event: Value,
    base: Option<u64>,
    cache: &mut Option<Value>,
) -> R<Value> {
    let start = event["kind"] == "start";
    let tx = db.begin_write()?;
    let mut table = tx.open_table(LOG)?;
    let mut old = Value::Null;
    let mut id = 0;
    let signature = p
        .modules()
        .iter()
        .map(|m| m.digest.clone())
        .collect::<Vec<_>>();
    if let Some(cached) = cache.as_ref() {
        old = cached.clone();
        id = old["revision"].as_u64().ok_or("missing revision")? + 1;
    } else {
        for row in table.iter()? {
            let (k, v) = row?;
            let rec: Value = serde_json::from_str(v.value())?;
            if k.value() != id
                || rec["revision"] != id
                || rec["program"] != json!(signature)
                || next(p, &old, &rec["event"])? != rec["action"]
            {
                return Err("journal replay mismatch".into());
            }
            old = rec;
            id += 1;
        }
    }
    if start != (id == 0) {
        return Err("invalid process start".into());
    }
    if base.is_some_and(|b| b != id - 1) {
        return Err("stale process revision".into());
    }
    if event["kind"] == "inspect" || (event["kind"] == "step" && old["action"]["tag"] != "Yield") {
        *cache = Some(old.clone());
        return Ok(old);
    }
    if event["kind"] == "fulfill" {
        let request = &old["action"];
        let kind = event["provider"].as_str().ok_or("expected provider")?;
        if request["tag"] != "Ask"
            || request["type"] != "Observation"
            || request["key"] != event["key"]
            || request["kind"] != kind
            || !matches!(
                kind,
                "Read" | "Dataset" | "Get" | "Html" | "Page" | "Bytes" | "List"
            )
        {
            return Err("read grant does not match pending request".into());
        }
        let input =
            crate::provider::acquire(request, event["target"].as_str().ok_or("expected target")?)?;
        let digest = ebo_modules::content_id(&serde_json::to_vec(&input)?);
        event = json!({"kind":"observation","input":input,"digest":digest,"key":request["key"],"provider":kind});
    }
    let action = next(p, &old, &event)?;
    let record = json!({"revision":id,"program":signature,"event":event,"action":action});
    let text = record.to_string();
    if text.len() > 8 << 20 {
        return Err("checkpoint exceeds 8 MiB".into());
    }
    table.insert(id, text.as_str())?;
    drop(table);
    tx.commit()?;
    *cache = Some(record.clone());
    Ok(record)
}
fn command(args: &[String]) -> R<()> {
    let [op, file, path, rest @ ..] = args else {
        return Err(crate::USAGE.into());
    };
    let p = link(file)?;
    if op == "branch" {
        let [rev, dest] = rest else {
            return Err(crate::USAGE.into());
        };
        let rev = rev.parse::<u64>()?;
        let db = Database::open(path)?;
        let last = advance(&p, &db, json!({"kind":"inspect"}), None, &mut None)?;
        if rev > last["revision"].as_u64().unwrap() {
            return Err("unknown revision".into());
        }
        let dest = std::path::Path::new(dest);
        let tmp = tempfile::NamedTempFile::new_in(
            dest.parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new(".")),
        )?;
        {
            use redb::ReadableDatabase;
            let read = db.begin_read()?;
            let input = read.open_table(LOG)?;
            let copy = Database::create(tmp.path())?;
            let tx = copy.begin_write()?;
            {
                let mut out = tx.open_table(LOG)?;
                for row in input.range(..=rev)? {
                    let (k, v) = row?;
                    out.insert(k.value(), v.value())?;
                }
            }
            tx.commit()?;
        }
        tmp.persist_noclobber(dest)?;
        println!("{}", json!({"branched":rev}));
        return Ok(());
    }
    if op == "resident" && rest.is_empty() {
        use std::io::{BufRead, Write};
        let db = Database::open(path)?;
        let mut cache = None;
        let initial = advance(&p, &db, json!({"kind":"inspect"}), None, &mut cache)?;
        println!("{initial}");
        std::io::stdout().flush()?;
        for line in std::io::stdin().lock().lines() {
            let e: Value = serde_json::from_str(&line?)?;
            let response = (|| -> R<Value> {
                let base = e["base"].as_u64().ok_or("expected base")?;
                let event = match e["kind"].as_str() {
                    Some("step" | "cancel" | "inspect") => json!({"kind":e["kind"]}),
                    Some("reply") => json!({"kind":"reply","key":e["key"],"input":e["input"]}),
                    _ => return Err("unsupported resident action".into()),
                };
                advance(&p, &db, event, Some(base), &mut cache)
            })()
            .unwrap_or_else(|err| json!({"error":err.to_string()}));
            println!("{response}");
            std::io::stdout().flush()?;
        }
        return Ok(());
    }
    if op == "schedule" {
        let rounds = path.parse::<usize>()?;
        if rest.is_empty() || rounds == 0 || rounds.saturating_mul(rest.len()) > 4096 {
            return Err("expected 1..4096 process slots".into());
        }
        for _ in 0..rounds {
            let mut active = false;
            for path in rest {
                let row = operate(&p, path, json!({"kind":"step"}), None)?;
                active |= row["action"]["tag"] == "Yield";
                println!(
                    "{}",
                    json!({"journal":path,"revision":row["revision"],"action":row["action"]})
                );
            }
            if !active {
                break;
            }
        }
        return Ok(());
    }
    let (event, base) = match (op.as_str(), rest) {
        ("fulfill", [base, flag, provider, key, target]) if flag == "--grant" => (
            json!({"kind":"fulfill","provider":provider,"key":key,"target":target}),
            Some(base.parse()?),
        ),
        ("start", [input]) => (
            json!({"kind":"start","input":serde_json::from_str::<Value>(input)?}),
            None,
        ),
        ("inspect", []) => (json!({"kind":"inspect"}), None),
        ("reply", [base, key, input]) => (
            json!({"kind":"reply","key":key,"input":serde_json::from_str::<Value>(input)?}),
            Some(base.parse()?),
        ),
        ("cancel", [base]) => (json!({"kind":"cancel"}), Some(base.parse()?)),
        _ => return Err(crate::USAGE.into()),
    };
    println!("{}", operate(&p, path, event, base)?);
    Ok(())
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    command(&args).map(|_| true).map_err(|e| e.to_string())
}
