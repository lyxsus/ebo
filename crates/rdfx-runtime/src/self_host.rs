//! Embedded RDFx libraries are ordinary program sources. Only the bundled
//! modules run here. The input program is inert syntax passed by value.
use crate::{
    program::{Value, offline_call},
    syntax_graph::{NS, Syntax},
};
use rdfx_modules::{Program, Source, content_id};
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, rc::Rc};

pub const TYPES: &str = include_str!("../../../examples/logic/types.rdfx");
pub const RDFS: &str = include_str!("../../../examples/logic/rdfs.rdfx");

pub(crate) fn library(name: &str, src: &str) -> Result<Program, String> {
    Program::link(Source::new(name, src), |_, path| match path {
        "./types.rdfx" => Ok(Source::new("types.rdfx", TYPES)),
        "./rdfs.rdfx" => Ok(Source::new("rdfs.rdfx", RDFS)),
        _ => Err(format!("unsupported embedded dependency {path}")),
    })
    .map_err(|e| e.to_string())
}

pub fn typecheck(tree: &Rc<Syntax>) -> Result<Json, String> {
    let program = library("types.rdfx", TYPES)?;
    let Value::Derivation(d) = offline_call(&program, "analyze", vec![Value::Syntax(tree.clone())])
        .map_err(|e| e.to_string())?
    else {
        return Err("typing library did not return a derivation".into());
    };
    let mut judgments = BTreeMap::new();
    for row in d.rows() {
        if matches!(row[1].as_str().strip_prefix(NS), Some("type" | "error"))
            && judgments.insert(row[0].clone(), row).is_some()
        {
            return Err("ambiguous type evidence".into());
        }
    }
    let mut diagnostics = vec![];
    let mut types = vec![];
    let mut reason = None;
    for (i, n) in tree.nodes().iter().enumerate() {
        let judgment = judgments.get(&n.id);
        let ty = judgment
            .filter(|row| row[1].as_str().strip_prefix(NS) == Some("type"))
            .and_then(|row| row[2].as_str().strip_prefix(NS));
        if ty.is_none() {
            let issue = judgment.and_then(|r| r[2].as_str().strip_prefix(NS));
            diagnostics.push(json!({"node":i,"span":n.span,"status":if issue.is_some(){"refuted"}else{"unknown"},"reason":issue.unwrap_or("no supporting derivation")}));
            if reason.is_none() {
                reason = judgment;
            }
        }
        types.push(ty);
    }
    let focus = reason.or_else(|| judgments.get(&tree.nodes()[tree.root()].id));
    let evidence = focus.map(|row| d.evidence(row.clone()).report());
    let bindings = tree
        .bindings()
        .iter()
        .map(|(name, i)| json!({"binding":name,"node":i,"type":types[*i]}))
        .collect::<Vec<_>>();
    Ok(
        json!({"ok":diagnostics.is_empty(),"profile":"rdfx-types/1","library":content_id(TYPES.as_bytes()),
        "source":tree.digest(),"result":types[tree.root()],"bindings":bindings,"diagnostics":diagnostics,
        "evidence":evidence,"derivation":d.report(),"nodes":types}),
    )
}
