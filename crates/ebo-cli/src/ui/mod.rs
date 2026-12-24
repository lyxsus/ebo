//! Local terminal adapters. Source programs cannot dispatch effects.
mod frames;
mod inspect;
mod play;
mod trace;
use crate::{USAGE, host, results, write_stdout};
use ebo_runtime::{
    interactive::{Cards, LiveRanker, Ranker, Render, Screen},
    program::Value,
};
use serde_json::{Value as Json, json};

type Result<T> = std::result::Result<T, String>;
fn explain(e: impl ToString) -> String {
    e.to_string()
}

pub fn run(op: &str, args: Vec<String>) -> Result<bool> {
    let mut words: Vec<_> = args.iter().map(String::as_str).collect();
    let html = words.first() == Some(&"--html");
    if html {
        words[0] = op;
    } else {
        words.insert(0, op);
    }
    let mut locked = false;
    let out = match words.as_slice() {
        ["inspect", arguments @ ..] => return inspect::run(arguments, html),
        [op @ ("replay" | "play"), arguments @ ..] => {
            let mut rest = arguments;
            // Neither UI operation can turn on network access.
            while let [option @ ("--locked" | "--offline"), tail @ ..] = rest {
                locked |= *option == "--locked";
                rest = tail;
            }
            let [file, export, key @ ..] = rest else {
                return Err(USAGE.into());
            };
            if *op == "play" && !html {
                return play::run(file, export, locked, key);
            }
            if *op == "play" {
                return Err(USAGE.into());
            }
            replay(file, export, key, html, locked)?
        }
        ["trace", data, program, binding, script, opts @ ..] => {
            trace::run(data, program, binding, script, opts, html)?
        }
        _ => return Err(USAGE.into()),
    };
    page(&out.to_string(), html)
}

/// Write a report, as JSON or inside the page that shows it.
fn page(out: &str, html: bool) -> Result<bool> {
    if html {
        // Untrusted RDF text must never terminate the inert JSON script.
        let data = out
            .replace('<', r"\u003c")
            .replace('>', r"\u003e")
            .replace('&', r"\u0026");
        return write_stdout(&include_str!("inspector.html").replacen("{{EBO_TRACE}}", &data, 1));
    }
    write_stdout(&format!("{out}\n"))
}

fn replay(file: &str, export: &str, key: &[&str], html: bool, locked: bool) -> Result<Json> {
    let (fixed, live);
    let mut runner = None;
    let (ranker, key) = match key {
        ["--model", path, rest @ ..] => {
            fixed = crate::neural::model(path)?;
            (Some(Ranker::Fixed(&fixed)), rest)
        }
        ["--live-ranker", path, "--device", kind, rest @ ..] => {
            let device = ebo_runtime::neural::device::Runner::new(crate::modules::device(kind)?);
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
    let list = frames::load(file, export, locked, ranker, html)?;
    if let Some(r) = &runner {
        r.check().map_err(explain)?;
    }
    let mut screen = Screen::default();
    let mut frames = Vec::new();
    for frames::Frame {
        render, mut info, ..
    } in list
    {
        let changes = screen.update(render.clone()).map_err(explain)?;
        if frames.is_empty() && !key.is_empty() {
            let k: Vec<_> = key.iter().map(|s| s.to_string()).collect();
            screen.select(k.clone()).map_err(explain)?;
            screen.focus(k).map_err(explain)?;
        }
        if screen.render() != Some(&render) {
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
    rows: &ebo_runtime::algebra::Rows,
    prefix: Option<&str>,
    watch: Option<&ebo_runtime::incremental::Watch>,
    cards: Option<&Cards>,
    html: bool,
) -> Json {
    let logical = |key: &[ebo_runtime::Ground]| {
        prefix
            .into_iter()
            .chain(key.iter().map(|g| g.text()))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let proofs = if html {
        rows.keys
            .iter()
            .map(|(key, proof)| json!({"key":logical(&key.to_vec()),"witnesses":results::evidence(proof.iter())}))
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    let rejected: Vec<_> = rows.rejected.iter().map(|(key,reason)| {
        let detail = html.then(||results::reason(reason));
        json!({"key":logical(key),"reason":ebo_runtime::interactive::reason(reason),"evidence":detail})
    }).collect();
    let maintenance = watch.map(results::maintenance);
    let changed = watch.map(|w| {
        w.changes()
            .reason_changed
            .iter()
            .map(|key| logical(key))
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
