//! The snapshot supplies the complete dependency record for each stable key.
//! No live observation grants are installed. Deleted keys evict their values.
use crate::app::{Result, call, link};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, Read, Write},
};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, entry, opts @ ..] = args.as_slice() else {
        return Err("expected maintain FILE ENTRY [--verify]".into());
    };
    let verify = match opts {
        [] => false,
        [s] if s == "--verify" => true,
        _ => return Err("unknown maintenance option".into()),
    };
    let p = link(file)?;
    let mut cache = BTreeMap::<String, (Value, Value)>::new();
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    for revision in 0u64.. {
        let mut line = String::new();
        let n = input
            .by_ref()
            .take(1048577)
            .read_line(&mut line)
            .map_err(err)?;
        if n == 0 {
            break;
        }
        if n > 1048576 {
            return Err("revision too large".into());
        }
        let rows: BTreeMap<String, Value> = serde_json::from_str(&line).map_err(err)?;
        let fresh = if verify { Some(link(file)?) } else { None };
        let mut next = BTreeMap::new();
        let mut changed = vec![];
        let mut recomputed = vec![];
        let mut values = BTreeMap::new();
        for (key, args) in rows {
            oxrdf::NamedNode::new(key.clone()).map_err(err)?;
            let inputs = args.as_array().ok_or("expected argument list per IRI")?;
            let prior = cache.get(&key);
            let value = match prior {
                Some((prev, v)) if prev == &args => v.clone(),
                _ => {
                    recomputed.push(key.clone());
                    call(&p, entry, inputs.clone())?
                }
            };
            if let Some(check) = &fresh
                && call(check, entry, inputs.clone())? != value
            {
                return Err(format!("fresh evaluation disagrees at {key}"));
            }
            if prior.is_none_or(|(_, v)| *v != value) {
                changed.push(key.clone())
            }
            values.insert(key.clone(), value.clone());
            next.insert(key, (args, value));
        }
        let removed = cache
            .keys()
            .filter(|k| !next.contains_key(*k))
            .collect::<Vec<_>>();
        writeln!(out,"{}",json!({"revision":revision,"values":values,"changed":changed,"recomputed":recomputed,"removed":removed})).map_err(err)?;
        out.flush().map_err(err)?;
        cache = next;
    }
    Ok(true)
}
