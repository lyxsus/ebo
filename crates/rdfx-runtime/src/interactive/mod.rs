//! Deterministic projections of immutable observations. A display key never
//! grants permission to act, and a displayed rank never changes membership.
use crate::{
    Ground,
    algebra::{Proof, Reason, Rows, Step},
    reason::{Basis, Fault},
};
use rdfx_modules::content_id;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
pub mod actions;
mod ranking;
pub use ranking::Cards;
pub type Key = Vec<String>;
type Result<T> = std::result::Result<T, Fault>;
fn err(s: impl Into<String>) -> Fault {
    Fault::new("U001", s)
}
fn hash(v: impl Serialize) -> String {
    content_id(&serde_json::to_vec(&v).expect("serializable evidence"))
}
fn iri(v: &Ground) -> Result<String> {
    match v {
        Ground::Iri(i) => Ok(i.as_str().into()),
        _ => Err(err("interactive keys require named IRIs")),
    }
}
pub fn reason(reason: &Reason) -> String {
    match reason {
        Reason::Missing => "no positive evidence".into(),
        Reason::Count {
            required,
            groups,
            column,
        } => format!(
            "requires {required} distinct {column}, found {}",
            groups.len()
        ),
        Reason::Excluded { pattern, .. } => format!("excluded by {pattern}"),
        Reason::Incomplete { pattern, .. } => format!("missing completeness for {pattern}"),
    }
}

// Snapshot labels and arena indexes may change without changing any evidence.
// Use asserted occurrences and grounded rule dependencies for the proof revision.
fn digest(proofs: &[Proof]) -> String {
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

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub key: Key,
    pub occurrence: String,
    pub proof_revision: String,
    pub witnesses: usize,
    pub score: Option<f64>,
    pub rank: usize,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Render {
    pub base: String,
    pub items: Vec<Item>,
    pub ranking: String,
}
impl Render {
    pub fn from_rows(base: &str, prefix: &[String], rows: &Rows) -> Result<Self> {
        if !rows.unproven().is_empty() || rows.rejected.values().any(Reason::incomplete) {
            return Err(err(
                "unresolved obligations or incomplete exclusion in card query",
            ));
        }
        let items = rows
            .keys
            .iter()
            .enumerate()
            .map(|(i, (k, p))| {
                let mut key = prefix.to_vec();
                for v in k {
                    key.push(iri(v)?);
                }
                Ok(Item {
                    occurrence: hash((base, &key)),
                    key,
                    rank: i + 1,
                    witnesses: p.len(),
                    proof_revision: digest(p),
                    score: None,
                })
            })
            .collect::<Result<_>>()?;
        let render = Self {
            base: base.into(),
            items,
            ranking: "key order".into(),
        };
        render.validate()?;
        Ok(render)
    }

    fn validate(&self) -> Result<()> {
        let mut keys = BTreeSet::new();
        let mut ids = BTreeSet::new();
        if self.base.is_empty() {
            return Err(err("missing base revision"));
        }
        for item in &self.items {
            if item.key.is_empty()
                || item
                    .key
                    .iter()
                    .any(|k| oxrdf::NamedNodeRef::new(k).is_err())
                || !keys.insert(&item.key)
            {
                return Err(err("invalid or duplicate logical key"));
            }
            if item.occurrence.is_empty()
                || !ids.insert(&item.occurrence)
                || item.score.is_some_and(|x| !x.is_finite())
                || item.rank == 0
            {
                return Err(err("invalid occurrence, rank or score"));
            }
        }
        Ok(())
    }
    pub fn diff(&self, next: &Self) -> Result<Changes> {
        self.validate()?;
        next.validate()?;
        let before: BTreeMap<_, _> = self.items.iter().map(|v| (&v.key, v)).collect();
        let mut changes = Changes::default();
        for v in &next.items {
            let Some(old) = before.get(&v.key) else {
                changes.added.push(v.key.clone());
                continue;
            };
            changes.kept.push(v.key.clone());
            if old.rank != v.rank {
                changes.moved.push(v.key.clone());
            }
            if old.score.map(f64::to_bits) != v.score.map(f64::to_bits) {
                changes.rescored.push(v.key.clone());
            }
            if old.proof_revision != v.proof_revision || old.witnesses != v.witnesses {
                changes.evidence_changed.push(v.key.clone());
            }
        }
        let after: BTreeSet<_> = next.items.iter().map(|v| &v.key).collect();
        changes.removed = self
            .items
            .iter()
            .filter(|v| !after.contains(&v.key))
            .map(|v| v.key.clone())
            .collect();
        Ok(changes)
    }
}
#[derive(Default, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    pub added: Vec<Key>,
    pub removed: Vec<Key>,
    pub kept: Vec<Key>,
    pub moved: Vec<Key>,
    pub rescored: Vec<Key>,
    pub evidence_changed: Vec<Key>,
}

/// The handle survives edits while its key is visible. Occurrence IDs identify
/// the source descriptions, not the host widget. Never transfer focus by index.
#[derive(Default, Debug, Serialize)]
pub struct Screen {
    pub focus: Option<Key>,
    pub selected: Option<Key>,
    pub pending: BTreeMap<String, Key>,
    #[serde(skip)]
    handles: BTreeMap<Key, u64>,
    #[serde(skip)]
    next: u64,
    #[serde(skip)]
    current: Option<Render>,
}
impl Screen {
    pub fn update(&mut self, next: Render) -> Result<Changes> {
        let delta = match &self.current {
            None => {
                next.validate()?;
                Changes {
                    added: next.items.iter().map(|v| v.key.clone()).collect(),
                    ..Default::default()
                }
            }
            Some(old) => old.diff(&next)?,
        };
        for k in &delta.removed {
            self.handles.remove(k);
        }
        for k in &delta.added {
            self.next += 1;
            self.handles.insert(k.clone(), self.next);
        }
        for slot in [&mut self.focus, &mut self.selected] {
            if slot.as_ref().is_some_and(|k| !self.handles.contains_key(k)) {
                *slot = None;
            }
        }
        // Reconcile the display model by key. Only a changed proof replaces
        // its evidence. Handles, pending requests and selection live outside it.
        let mut prior: BTreeMap<_, _> = self
            .current
            .take()
            .into_iter()
            .flat_map(|r| r.items)
            .map(|item| (item.key.clone(), item))
            .collect();
        let moved: BTreeSet<_> = delta.moved.iter().collect();
        let scored: BTreeSet<_> = delta.rescored.iter().collect();
        let changed: BTreeSet<_> = delta.evidence_changed.iter().collect();
        let items = next
            .items
            .into_iter()
            .map(|item| {
                let Some(mut row) = prior.remove(&item.key) else {
                    return item;
                };
                row.occurrence = item.occurrence;
                if moved.contains(&item.key) {
                    row.rank = item.rank;
                }
                if scored.contains(&item.key) {
                    row.score = item.score;
                }
                if changed.contains(&item.key) {
                    row.proof_revision = item.proof_revision;
                    row.witnesses = item.witnesses;
                }
                row
            })
            .collect();
        self.current = Some(Render { items, ..next });
        Ok(delta)
    }
    pub fn handle(&self, key: &[String]) -> Option<u64> {
        self.handles.get(key).copied()
    }
    pub fn render(&self) -> Option<&Render> {
        self.current.as_ref()
    }
    pub fn select(&mut self, key: Key) -> Result<()> {
        if !self.handles.contains_key(&key) {
            return Err(err("selection is outside the current view"));
        }
        self.selected = Some(key);
        Ok(())
    }
    pub fn focus(&mut self, key: Key) -> Result<()> {
        if !self.handles.contains_key(&key) {
            return Err(err("focus is outside the current view"));
        }
        self.focus = Some(key);
        Ok(())
    }
    pub fn describe(&self) -> Value {
        let handles: Vec<_> = self
            .handles
            .iter()
            .map(|(k, h)| json!({"key":k,"handle":h}))
            .collect();
        json!({"state":self,"handles":handles,"render":self.current})
    }
}
