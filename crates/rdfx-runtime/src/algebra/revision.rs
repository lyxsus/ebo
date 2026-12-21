//! Canonical proof comparison shared by watches and interactive views.
use super::{Proof, Reason, Step};
use crate::{Ground, reason::Basis};
use rdfx_modules::content_id;
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
pub(crate) fn hash(v: impl Serialize) -> String {
    content_id(&serde_json::to_vec(&v).expect("serializable evidence"))
}
// Snapshot labels and arena indexes may change without changing any evidence.
// Use asserted occurrences and grounded rule dependencies for the proof revision.
pub(crate) fn digest(proofs: &[Proof]) -> String {
    let mut witnesses = Vec::new();
    for proof in proofs {
        let mut steps = Vec::new();
        for step in proof {
            steps.push(match step.as_ref() {
                Step::Body {
                    site,
                    terms,
                    paths,
                    derivations,
                    checks,
                    unproven,
                    ..
                } => {
                    let bindings: Vec<_> = terms.iter().map(|(k, v)| (k, v.text())).collect();
                    let assertions: Vec<_> = paths
                        .iter()
                        .map(|path| {
                            path.iter()
                                .map(|a| {
                                    let origins: Vec<_> = a
                                        .origins
                                        .iter()
                                        .map(|o| {
                                            (
                                                o.source.as_ref(),
                                                &o.events,
                                                o.ranges
                                                    .iter()
                                                    .map(|r| {
                                                        (u32::from(r.start()), u32::from(r.end()))
                                                    })
                                                    .collect::<Vec<_>>(),
                                            )
                                        })
                                        .collect();
                                    (a.triple.each_ref().map(Ground::text), origins)
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    let rules: Vec<_> = derivations
                        .iter()
                        .map(|trace| {
                            let facts: BTreeMap<_, _> = trace.steps().into_iter().collect();
                            let mut rules: Vec<_> = facts
                                .values()
                                .filter_map(|f| {
                                    if let Basis::Derived { rule, premises } = &f.basis {
                                        Some((
                                            rule,
                                            f.triple.each_ref().map(Ground::text),
                                            premises
                                                .iter()
                                                .map(|p| {
                                                    facts[p].triple.each_ref().map(Ground::text)
                                                })
                                                .collect::<Vec<_>>(),
                                        ))
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            rules.sort();
                            rules
                        })
                        .collect();
                    let checks: Vec<_> = checks
                        .iter()
                        .map(|c| (&c.site, &c.expected, c.status.name(), &c.reason))
                        .collect();
                    json!([site, bindings, assertions, rules, checks, unproven.len()])
                }
                Step::Group {
                    column,
                    required,
                    groups,
                } => json!([
                    column,
                    required,
                    groups
                        .iter()
                        .map(|(k, p)| (k.text(), digest(p)))
                        .collect::<Vec<_>>()
                ]),
                Step::Absent { pattern, complete } => json!([
                    pattern,
                    complete.iter().map(|s| s.as_str()).collect::<Vec<_>>()
                ]),
            });
        }
        witnesses.push(hash(steps));
    }
    witnesses.sort();
    hash(witnesses)
}

pub(crate) fn refusal(r: &Reason) -> String {
    match r {
        Reason::Missing => "missing".into(),
        Reason::Count {
            column,
            required,
            groups,
        } => hash((
            "count",
            column,
            required,
            groups
                .iter()
                .map(|(k, p)| (k.text(), digest(p)))
                .collect::<Vec<_>>(),
        )),
        Reason::Excluded { pattern, witnesses } => hash(("excluded", pattern, digest(witnesses))),
        Reason::Incomplete { pattern, missing } => hash((
            "incomplete",
            pattern,
            missing.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        )),
    }
}
