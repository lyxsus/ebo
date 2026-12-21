//! Local terminal adapters. Source programs cannot dispatch effects.
mod inspect;
mod trace;
use crate::{USAGE, host, results, write_stdout};
use rdfx_runtime::{
    interactive::{Cards, LiveRanker, Ranker, Render, Screen},
    program::Value,
};
use serde_json::{Value as Json, json};

type Result<T> = std::result::Result<T, String>;
fn explain(e: impl ToString) -> String {
    e.to_string()
}

pub fn run(args: Vec<String>) -> Result<bool> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    let (html, words) = match words.as_slice() {
        ["--html", rest @ ..] => (true, rest),
        all => (false, all),
    };
    let out = match words {
        ["inspect", file, graphs @ ..] => inspect::read(file, graphs)?,
        ["replay", file, export, key @ ..] => replay(file, export, key, html)?,
        ["trace", data, program, binding, script, opts @ ..] => {
            trace::run(data, program, binding, script, opts, html)?
        }
        _ => return Err(USAGE.into()),
    };
    if html {
        // Untrusted RDF text must never terminate the inert JSON script.
        let data = out
            .to_string()
            .replace('<', r"\u003c")
            .replace('>', r"\u003e")
            .replace('&', r"\u0026");
        return write_stdout(&include_str!("inspector.html").replacen("{{RDFX_TRACE}}", &data, 1));
    }
    write_stdout(&format!("{out}\n"))
}

fn replay(file: &str, export: &str, key: &[&str], html: bool) -> Result<Json> {
    let (fixed, live);
    let mut runner = None;
    let (ranker, key) = match key {
        ["--model", path, rest @ ..] => {
            fixed = crate::neural::model(path)?;
            (Some(Ranker::Fixed(&fixed)), rest)
        }
        ["--live-ranker", path, "--device", kind, rest @ ..] => {
            let device = rdfx_runtime::neural::device::Runner::new(crate::modules::device(kind)?);
            live = LiveRanker::new(crate::neural::model(path)?)
                .map_err(explain)?
                .with_device(device.clone());
            runner = Some(device);
            (Some(Ranker::Live(&live)), rest)
        }
        ["--live-ranker", path, rest @ ..] => {
            live = LiveRanker::new(crate::neural::model(path)?).map_err(explain)?;
            (Some(Ranker::Live(&live)), rest)
        }
        _ => (None, key),
    };
    if key.iter().any(|v| v.starts_with("--")) {
        return Err(USAGE.into());
    }
    let Value::List(list) = host::selected_with_ranker(file, export, ranker)? else {
        return Err("expected a list of watches or card sets".into());
    };
    if list.is_empty() {
        return Err("empty replay".into());
    }
    if let Some(r) = &runner {
        r.check().map_err(explain)?;
    }
    let mut screen = Screen::default();
    let mut frames = Vec::new();
    for entry in list {
        let mut info = match &entry {
            Value::Watch(w) => details(&w.current(), None, Some(w), None, html),
            Value::Cards(c) => details(&c.rows(), Some(c.scope()), c.watch(), Some(c), html),
            _ => return Err("expected a watch or card set".into()),
        };
        let (frame, fresh) = match entry {
            Value::Watch(w) => {
                let base = w.view().identity();
                let expected = w.verified_rows().map_err(explain)?;
                (
                    Render::from_rows(base, &[], &w.current()).map_err(explain)?,
                    Render::from_rows(base, &[], &expected).map_err(explain)?,
                )
            }
            Value::Cards(c) => (c.render().clone(), c.rebuild_with(ranker).map_err(explain)?),
            _ => return Err("history items must be watches or card sets".into()),
        };
        let changes = screen.update(frame).map_err(explain)?;
        if frames.is_empty() && !key.is_empty() {
            let k: Vec<_> = key.iter().map(|s| s.to_string()).collect();
            screen.select(k.clone()).map_err(explain)?;
            screen.focus(k).map_err(explain)?;
        }
        if screen.render() != Some(&fresh) {
            return Err("display differs from a fresh render".into());
        }
        info["display"] = screen.describe();
        info["changes"] = json!(changes);
        info["verified"] = json!(true);
        frames.push(info);
    }
    let mut result = json!({"frames":frames});
    if let Some(r) = runner {
        result["device"] = json!(r.take_receipts());
    }
    Ok(result)
}

// Keep each revision's evidence once, even when a script dispatches and
// redelivers several intents without changing the graph.
fn details(
    rows: &rdfx_runtime::algebra::Rows,
    prefix: Option<&str>,
    watch: Option<&rdfx_runtime::incremental::Watch>,
    cards: Option<&Cards>,
    html: bool,
) -> Json {
    let logical = |key: &rdfx_runtime::algebra::Key| {
        prefix
            .into_iter()
            .chain(key.iter().map(|g| g.text()))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let proofs = if html {
        rows.keys
            .iter()
            .map(|(key, proof)| json!({"key":logical(key),"witnesses":results::evidence(proof)}))
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    let rejected: Vec<_> = rows.rejected.iter().map(|(key,reason)| {
        let detail = html.then(||results::reason(reason));
        json!({"key":logical(key),"reason":rdfx_runtime::interactive::reason(reason),"evidence":detail})
    }).collect();
    let maintenance = watch.map(results::maintenance);
    let changed = watch.map(|w| {
        w.changes()
            .reason_changed
            .iter()
            .map(logical)
            .collect::<Vec<_>>()
    });
    let features = cards
        .and_then(Cards::feature_watch)
        .map(results::maintenance);
    let work = cards
        .and_then(Cards::rank_work)
        .map(|(evaluated, reused)| json!({"evaluated":evaluated,"reused":reused}));
    let input = cards.and_then(Cards::ranker_input).map(|frame| {
        json!({"snapshot":frame.header().snapshot, "axes":frame.header().axes, "values":frame.rows().collect::<Vec<_>>()})
    });
    let mut detail = json!({"proofs":proofs, "rejected":rejected, "reasonChanged":changed, "maintenance":maintenance,
        "features":features, "rankerInput":input, "rankWork":work});
    if let Some(index) = cards.and_then(Cards::device_batch) {
        detail["deviceBatch"] = json!(index);
    }
    detail
}
