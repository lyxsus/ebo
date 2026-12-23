//! An empty answer is a valid answer. Warn only when a required property
//! never occurs in the graph and one with a similar spelling does.
use super::{Engine, Env};
use crate::{
    algebra::{Operation, Operator, Plan},
    view::View,
};
use ebo_core::{Ground, Iri};
use ebo_syntax::Node;
use oxrdf::vocab::rdf;
use std::collections::BTreeSet;

// Only conjuncts must hold. An absent alternative or exclusion explains
// nothing. Plans share their parts, so visit each part once.
fn required(plan: &Plan) -> BTreeSet<Iri> {
    let mut out = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut open = vec![plan];
    while let Some(plan) = open.pop() {
        if !seen.insert(std::ptr::from_ref(plan.op.as_ref())) {
            continue;
        }
        match plan.op.as_ref() {
            Operation::Leaf { pattern, .. } => {
                out.extend(pattern.atoms().iter().map(|a| a.predicate.value.clone()))
            }
            Operation::Project(input, _) | Operation::AtLeast { input, .. } => open.push(input),
            Operation::Combine(Operator::Join, a, b) => open.extend([a, b]),
            Operation::Combine(Operator::Minus, a, _) => open.push(a),
            Operation::Combine(Operator::Union, ..) => (),
        }
    }
    out
}

fn split(iri: &str) -> (&str, &str) {
    iri.split_at(iri.rfind(['#', '/', ':']).map_or(0, |i| i + 1))
}

impl Engine<'_> {
    pub(super) fn explain_empty(&mut self, env: &Env, node: &Node, view: &View, plan: &Plan) {
        let used: BTreeSet<&str> = view
            .facts()
            .filter_map(|f| match &f.triple[1] {
                Ground::Iri(i) => Some(i.as_str()),
                _ => None,
            })
            .collect();
        if used.is_empty() {
            return;
        }
        for iri in required(plan) {
            if iri.as_ref().as_ref() == rdf::TYPE || used.contains(iri.as_str()) {
                continue;
            }
            let (base, name) = split(iri.as_str());
            let Some(near) = ebo_modules::nearest(
                name,
                used.iter()
                    .map(|u| split(u))
                    .filter(|u| u.0 == base)
                    .map(|u| u.1),
            ) else {
                continue;
            };
            let text =
                format!("no fact in this graph has the property {name}. Did you mean {near}?");
            let warning = self.error(env, node, "W001", text);
            let same = |w: &ebo_modules::Problem| w.to_string() == warning.to_string();
            if self.warnings.len() < 20 && !self.warnings.iter().any(same) {
                self.warnings.push(warning);
            }
        }
    }
}
