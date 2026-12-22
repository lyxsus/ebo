//! An Ebo function sees an immutable dataset. Only the host can commit its proposal.
use crate::{
    app::{Result, decode, encode, link},
    db,
};
use ebo_runtime::{
    program::{Value, offline_call},
    view::Data,
};
use serde_json::{Value as Json, json};
use std::rc::Rc;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn graph(value: Option<Value>) -> Result<String> {
    match value {
        Some(Value::Graph(g)) => Ok(g.dataset.to_ebo()),
        _ => Err("expected a graph in the transaction delta".into()),
    }
}
pub fn invoke(
    p: &ebo_modules::Program,
    file: &str,
    base: &str,
    f: &str,
    input: Json,
    write: bool,
) -> Result<Json> {
    let (revision, text) = db::snapshot(file, base).map_err(err)?;
    let data = Data::new(format!("{file}@{revision}"), db::parse(&text).map_err(err)?);
    let result =
        offline_call(p, f, vec![Value::Graph(Rc::new(data)), decode(input)?]).map_err(err)?;
    if !write {
        return Ok(json!({"revision":revision,"value":encode(result)?}));
    }
    let Value::Record(mut fields) = result else {
        return Err("expected a transaction decision".into());
    };
    let value = encode(fields.remove("value").ok_or("missing decision value")?)?;
    match fields.remove("commit") {
        Some(Value::Bool(false)) if fields.is_empty() => {
            Ok(json!({"revision":revision,"committed":false,"value":value}))
        }
        Some(Value::Bool(true)) if fields.len() == 2 => {
            let del = graph(fields.remove("delete"))?;
            let add = graph(fields.remove("insert"))?;
            let receipt = db::apply_patch(file, revision, del, add).map_err(err)?;
            Ok(
                json!({"revision":receipt["revision"],"committed":true,"value":value,"receipt":receipt}),
            )
        }
        _ => Err("expected commit, value and both delta graphs on approval".into()),
    }
}
pub fn run(args: Vec<String>) -> Result<bool> {
    if let [mode, file, start, end, path, fun] = args.as_slice()
        && mode == "replay"
    {
        return replay(
            file,
            start.parse().map_err(|_| "invalid start")?,
            end,
            path,
            fun,
        );
    }
    if let [mode, file, start, end, path, fun, workers] = args.as_slice()
        && mode == "watch"
    {
        return watch(
            file,
            start.parse().map_err(|_| "invalid start")?,
            end,
            path,
            fun,
            workers.parse().map_err(|_| "invalid workers")?,
        );
    }
    let [mode, file, base, path, f, input] = args.as_slice() else {
        return Err("expected dataset read|write DB REV FILE FUNCTION JSON".into());
    };
    let write = match mode.as_str() {
        "read" => false,
        "write" => true,
        _ => return Err("expected read or write".into()),
    };
    let result = invoke(
        &link(path)?,
        file,
        base,
        f,
        serde_json::from_str(input).map_err(err)?,
        write,
    )?;
    println!("{result}");
    Ok(true)
}

fn watch(file: &str, start: u64, end: &str, path: &str, fun: &str, workers: usize) -> Result<bool> {
    use std::{io::Write, thread};
    if !(1..=16).contains(&workers) {
        return Err("expected 1..16 workers".into());
    }
    let end = db::snapshot(file, end).map_err(err)?.0;
    if start == 0 || start > end {
        return Err("invalid revision interval".into());
    }
    let source = std::fs::read_to_string(path).map_err(err)?;
    let mut previous = None;
    let mut revisions = start..=end;
    let mut out = std::io::stdout().lock();
    loop {
        let mut batch = vec![];
        for rev in revisions.by_ref().take(workers) {
            let (_, text) = db::snapshot(file, &rev.to_string()).map_err(err)?;
            batch.push((rev, text));
        }
        if batch.is_empty() {
            return Ok(true);
        }
        let results = thread::scope(|scope| -> Result<Vec<_>> {
            let mut jobs = vec![];
            for (rev, text) in batch {
                let src = ebo_modules::Source::new(path, source.clone());
                jobs.push(
                    thread::Builder::new()
                        .stack_size(32 << 20)
                        .spawn_scoped(scope, move || -> Result<_> {
                            let p = ebo_modules::Program::link(src, |_, _| {
                                Err("watch requires a standalone module".into())
                            })
                            .map_err(err)?;
                            let data =
                                Data::new(format!("{file}@{rev}"), db::parse(&text).map_err(err)?);
                            let result = offline_call(
                                &p,
                                fun,
                                vec![
                                    Value::Graph(Rc::new(data)),
                                    Value::Integer(i64::try_from(rev).map_err(err)?),
                                ],
                            )
                            .map_err(err)?;
                            Ok((rev, encode(result)?))
                        })
                        .map_err(err)?,
                );
            }
            jobs.into_iter()
                .map(|j| j.join().map_err(|_| "worker failed")?)
                .collect()
        })?;
        for (revision, value) in results {
            let changed = previous.as_ref() != Some(&value);
            writeln!(
                out,
                "{}",
                json!({"revision":revision,"value":value,"changed":changed})
            )
            .map_err(err)?;
            previous = Some(value);
        }
        out.flush().map_err(err)?;
    }
}

fn replay(file: &str, start: u64, end: &str, path: &str, fun: &str) -> Result<bool> {
    let p = link(path)?;
    let mut vm = ebo_runtime::program::vm::Prepared::new(&p);
    let end = db::snapshot(file, end).map_err(err)?.0;
    if start == 0 || start > end {
        return Err("invalid revision interval".into());
    }
    for rev in start..=end {
        let (_, text) = db::snapshot(file, &rev.to_string()).map_err(err)?;
        let data = Data::new(format!("{file}@{rev}"), db::parse(&text).map_err(err)?);
        let args = vec![
            Value::Graph(Rc::new(data)),
            Value::Integer(i64::try_from(rev).map_err(err)?),
        ];
        let reference = encode(offline_call(&p, fun, args.clone()).map_err(err)?)?;
        let (actual, compiled) = vm.call(fun, args).map_err(err)?;
        let value = encode(actual)?;
        if value != reference {
            return Err(format!("VM disagreement at revision {rev}"));
        }
        println!(
            "{}",
            json!({"revision":rev,"value":value,"newBlocks":compiled})
        );
    }
    Ok(true)
}
