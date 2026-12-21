use crate::{USAGE, host, results, write_stdout};
use oxrdf::{GraphName, NamedNode};
use rdfx_runtime::{
    incremental::Watch,
    program::Value,
    reason::Regime,
    store::{Document, Edit, Revision, Store},
    validation::validate,
    view::{Data, View},
};
use serde_json::json;
use std::{fs, path::Path, rc::Rc};

fn doc(path: &str) -> Result<Document, String> {
    let label = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("expected a data file")?;
    let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(Document::new(label, text))
}
fn info(r: &Revision) -> serde_json::Value {
    json!({"id":r.id,"sequence":r.sequence,"name":r.name,"triples":r.data.dataset.triple_count(),"namedGraphs":r.data.dataset.named_graphs().len()})
}
pub fn run(args: Vec<String>) -> Result<bool, String> {
    let [op, dir, opts @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let store = Store::at(dir);
    let revision = match (op.as_str(), opts) {
        ("init", [path]) => store.initialize(doc(path)?),
        ("head", []) => store.head(),
        ("show", []) => {
            return write_stdout(
                &store
                    .head()
                    .map_err(|e| e.to_string())?
                    .data
                    .dataset
                    .to_rdfx(),
            );
        }
        ("show", [id]) => {
            let mut text = None;
            store
                .replay(|r| {
                    if &r.id == id {
                        text = Some(r.data.dataset.to_rdfx());
                    }
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
            return write_stdout(&text.ok_or("unknown revision")?);
        }
        ("apply", [base, name, options @ ..]) => {
            let mut edit = Edit::default();
            for pair in options.chunks(2) {
                let [op, v] = pair else {
                    return Err(USAGE.into());
                };
                match op.as_str() {
                    "--graph" if edit.graph.is_none() => edit.graph = Some(v.clone()),
                    "--remove" if edit.remove.is_none() => edit.remove = Some(doc(v)?),
                    "--add" if edit.add.is_none() => edit.add = Some(doc(v)?),
                    _ => return Err(USAGE.into()),
                }
            }
            store.apply(base, name, edit)
        }
        ("watch", [program, binding, options @ ..]) => {
            return watch(&store, program, binding, options);
        }
        _ => return Err(USAGE.into()),
    }
    .map_err(|e| e.to_string())?;
    write_stdout(&format!("{}\n", info(&revision)))
}

fn watch(store: &Store, path: &str, binding: &str, args: &[String]) -> Result<bool, String> {
    let mut graph = None;
    let mut profile = None;
    let mut by = vec![];
    let mut complete = std::collections::BTreeSet::new();
    let mut shapes = None;
    let mut verify = false;
    let mut opts = args.iter().map(String::as_str);
    while let Some(option) = opts.next() {
        match option {
            "--graph" if graph.is_none() => {
                graph = Some(GraphName::NamedNode(
                    NamedNode::new(opts.next().ok_or(USAGE)?).map_err(|e| e.to_string())?,
                ))
            }
            "--infer" if profile.is_none() => {
                profile = Some(match opts.next() {
                    Some("none") => Regime::None,
                    Some("subclass") => Regime::Subclass,
                    Some("rdfs" | "rdfsClosure") => Regime::Rdfs,
                    Some("owlRL") => Regime::OwlRl,
                    _ => return Err(USAGE.into()),
                })
            }
            "--complete" => {
                let predicate =
                    NamedNode::new(opts.next().ok_or(USAGE)?).map_err(|e| e.to_string())?;
                complete.insert(std::sync::Arc::new(predicate));
            }
            "--by" => {
                let col = opts.next().ok_or(USAGE)?;
                by.push(format!("?{}", col.trim_start_matches('?')));
            }
            "--shapes" if shapes.is_none() => {
                let doc = doc(opts.next().ok_or(USAGE)?)?;
                let raw = Data::load(&doc.label, doc.text.as_bytes())?;
                shapes = Some(
                    View::new(
                        raw.into(),
                        Regime::None,
                        GraphName::DefaultGraph,
                        Default::default(),
                    )
                    .map_err(|e| e.to_string())?,
                );
            }
            "--verify" if !verify => verify = true,
            _ => return Err(USAGE.into()),
        }
    }
    let Value::Pattern(plan) = host::selected(path, binding)? else {
        return Err("select a pattern for store watch".into());
    };
    let mut state: Option<Watch> = None;
    let mut history = vec![];
    let mut unresolved = false;
    store
        .replay(|revision| {
            let view: Rc<_> = match &state {
                None => View::tracked(
                    revision.data.clone(),
                    profile.unwrap_or(Regime::None),
                    graph.clone().unwrap_or(GraphName::DefaultGraph),
                    complete.clone(),
                )?,
                Some(prior) => prior.view().revise(revision.data.clone())?,
            }
            .into();
            let next = match &state {
                None => Watch::new(view.clone(), plan.clone(), &by)?,
                Some(prior) => prior.advance(view.clone())?,
            };
            if verify {
                next.verify()?;
            }
            let mut output = info(revision);
            unresolved |= next.incomplete() || next.unproven();
            output["watch"] = results::watch(&next);
            output["verified"] = json!(verify);
            if let Some(shapes) = &shapes {
                let report = validate(&view, shapes)?;
                output["validation"] = results::json_value(&Value::Validation(report.into()));
            }
            history.push(output);
            state = Some(next);
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    let written = write_stdout(&format!("{}\n", json!({"revisions":history})))?;
    if unresolved {
        eprintln!("[J001] unresolved watch results. Check completeness and signature obligations.");
    }
    Ok(written && !unresolved)
}
