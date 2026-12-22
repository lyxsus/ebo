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
                && matches!(v["type"].as_str(), Some("Bool" | "Int" | "String")) => {}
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
    let tx = db.begin_write()?;
    let mut table = tx.open_table(LOG)?;
    let mut old = Value::Null;
    let mut id = 0;
    let signature = p
        .modules()
        .iter()
        .map(|m| m.digest.clone())
        .collect::<Vec<_>>();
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
    if start != (id == 0) {
        return Err("invalid process start".into());
    }
    if base.is_some_and(|b| b != id - 1) {
        return Err("stale process revision".into());
    }
    if event["kind"] == "inspect" || (event["kind"] == "step" && old["action"]["tag"] != "Yield") {
        return Ok(old);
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
    Ok(record)
}
fn command(args: &[String]) -> R<()> {
    let [op, file, path, rest @ ..] = args else {
        return Err("process OP FILE JOURNAL ...".into());
    };
    let p = link(file)?;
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
    let (event,base)=match (op.as_str(),rest){
 ("start",[input])=>(json!({"kind":"start","input":serde_json::from_str::<Value>(input)?}),None),
 ("inspect",[])=>(json!({"kind":"inspect"}),None),
 ("reply",[base,key,input])=>(json!({"kind":"reply","key":key,"input":serde_json::from_str::<Value>(input)?}),Some(base.parse()?)),
 ("cancel",[base])=>(json!({"kind":"cancel"}),Some(base.parse()?)),
 _=>return Err("process start FILE LOG JSON | schedule FILE ROUNDS LOG... | inspect FILE LOG | reply FILE LOG BASE KEY JSON | cancel FILE LOG BASE".into())
 };
    println!("{}", operate(&p, path, event, base)?);
    Ok(())
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    command(&args).map(|_| true).map_err(|e| e.to_string())
}
