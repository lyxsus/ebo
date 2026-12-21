//! Local terminal adapters. Source programs cannot dispatch effects.
mod inspect;
mod trace;
use crate::{USAGE, host, write_stdout};
use rdfx_runtime::{
    interactive::{Render, Screen},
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
            trace::run(data, program, binding, script, opts)?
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
    let (model, key) = match key {
        ["--model", path, key @ ..] => (Some(crate::neural::model(path)?), key),
        _ => (None, key),
    };
    let Value::List(list) = host::selected_with_model(file, export, model.as_ref())? else {
        return Err("expected a list of watches or card sets".into());
    };
    if list.is_empty() {
        return Err("empty replay".into());
    }
    let mut screen = Screen::default();
    let mut frames = Vec::new();
    for entry in list {
        let proofs = if html {
            let (rows, prefix) = match &entry {
                Value::Watch(w) => (std::rc::Rc::new(w.rows()), vec![]),
                Value::Cards(c) => (
                    c.rows(),
                    c.render()
                        .items
                        .first()
                        .map(|i| vec![i.key[0].clone()])
                        .unwrap_or_default(),
                ),
                _ => return Err("expected a watch or card set".into()),
            };
            rows.keys
                .iter()
                .map(|(key, proof)| {
                    let mut logical = prefix.clone();
                    logical.extend(key.iter().map(|g| g.text().to_string()));
                    json!({"key":logical,"witnesses":crate::results::evidence(proof)})
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let (frame, fresh) = match entry {
            Value::Watch(w) => {
                let base = w.view().identity();
                let expected = w.verified_rows().map_err(explain)?;
                (
                    Render::from_rows(base, &[], &w.rows()).map_err(explain)?,
                    Render::from_rows(base, &[], &expected).map_err(explain)?,
                )
            }
            Value::Cards(c) => (
                c.render().clone(),
                c.rebuild(model.as_ref()).map_err(explain)?,
            ),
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
        frames.push(
            json!({"display":screen.describe(),"changes":changes,"verified":true,"proofs":proofs}),
        );
    }
    Ok(json!({"frames":frames}))
}
