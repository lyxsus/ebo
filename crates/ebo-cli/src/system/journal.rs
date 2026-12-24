//! Journals: folders of checksummed edits, which `ebo-runtime` keeps.
use super::{err, field, items, record, text, word};
use crate::{
    app::{Result, decode},
    host, results,
};
use ebo_runtime::{
    incremental::Watch,
    program::Value,
    reason::Regime,
    store::{Document, Edit, Revision, Store},
    validation::validate,
    view::{Data, View},
};
use oxrdf::{GraphName, NamedNode};
use serde_json::json;
use std::{collections::BTreeSet, rc::Rc, sync::Arc};

fn info(r: &Revision) -> serde_json::Value {
    json!({"id":r.id,"sequence":r.sequence,"name":r.name,"triples":r.data.dataset.triple_count(),"namedGraphs":r.data.dataset.named_graphs().len()})
}

fn document(value: &Value) -> Result<Document> {
    let label = word(field(value, "label")?)?;
    Ok(Document::new(label, word(field(value, "text")?)?))
}

/// What a value is, unless it is null.
fn known<T>(value: &Value, read: impl Fn(&Value) -> Result<T>) -> Result<Option<T>> {
    match value {
        Value::Null => Ok(None),
        value => read(value).map(Some),
    }
}

fn node(value: &Value) -> Result<NamedNode> {
    NamedNode::new(word(value)?).map_err(err)
}

/// The data of a revision, or of the last one for `head`.
fn data(store: &Store, id: &str) -> Result<Rc<Data>> {
    if id == "head" {
        return Ok(store.head().map_err(err)?.data);
    }
    let mut found = None;
    let visit = |r: &Revision| {
        if r.id == id {
            found = Some(r.data.clone());
        }
        Ok(())
    };
    store.replay(visit).map_err(err)?;
    found.ok_or("unknown revision".into())
}

/// Follow a pattern through every revision.
fn watch(store: &Store, value: &Value) -> Result<Value> {
    let graph = known(field(value, "within")?, node)?;
    let graph = graph.map_or(GraphName::DefaultGraph, GraphName::NamedNode);
    let regime = match word(field(value, "infer")?)? {
        "subclass" => Regime::Subclass,
        "rdfs" => Regime::Rdfs,
        "owlRL" => Regime::OwlRl,
        _ => Regime::None,
    };
    let complete = items(field(value, "complete")?)?.iter();
    let complete = complete.map(|p| Ok(Arc::new(node(p)?)));
    let complete = complete.collect::<Result<BTreeSet<_>>>()?;
    let by = items(field(value, "by")?)?.iter();
    let by = by.map(|c| Ok(word(c)?.to_owned()));
    let by = by.collect::<Result<Vec<_>>>()?;
    let verify = matches!(field(value, "verify")?, Value::Bool(true));
    let shapes = known(field(value, "shapes")?, |shapes| {
        let doc = document(shapes)?;
        let raw = Data::load(&doc.label, doc.text.as_bytes())?;
        let graph = GraphName::DefaultGraph;
        View::new(raw.into(), Regime::None, graph, Default::default()).map_err(err)
    })?;
    let program = word(field(value, "program")?)?;
    let Value::Pattern(plan) = host::selected(program, word(field(value, "binding")?)?)? else {
        return Err("select a pattern to watch".into());
    };
    let mut state: Option<Watch> = None;
    let (mut history, mut unresolved) = (vec![], false);
    store
        .replay(|revision| {
            let view: Rc<_> = match &state {
                None => View::tracked(
                    revision.data.clone(),
                    regime,
                    graph.clone(),
                    complete.clone(),
                )?,
                Some(prior) => prior.view().revise(revision.data.clone())?,
            }
            .into();
            let next = match &state {
                None => Watch::new(view.clone(), *plan.clone(), &by)?,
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
        .map_err(err)?;
    Ok(record([
        ("report", text(json!({"revisions":history}).to_string())),
        ("unresolved", Value::Bool(unresolved)),
    ]))
}

pub fn perform(primitive: &str, value: &Value) -> Result<Value> {
    let store = Store::at(word(field(value, "folder")?)?);
    let revision = match primitive {
        "journalHead" => store.head(),
        "journalStart" => store.initialize(document(field(value, "data")?)?),
        "journalEdit" => {
            let edit = Edit {
                graph: known(field(value, "within")?, |g| Ok(word(g)?.to_owned()))?,
                remove: known(field(value, "remove")?, document)?,
                add: known(field(value, "add")?, document)?,
            };
            let base = word(field(value, "base")?)?;
            store.apply(base, word(field(value, "name")?)?, edit)
        }
        "journalData" => {
            return Ok(Value::Graph(data(&store, word(field(value, "id")?)?)?));
        }
        "journalWatch" => return watch(&store, value),
        _ => return Err(format!("unknown primitive {primitive}")),
    };
    decode(info(&revision.map_err(err)?))
}
