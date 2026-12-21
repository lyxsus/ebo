//! Incrementally maintained positive projections. The reverse index stores
//! complete assignments, including private slots. Revisions share no local
//! numeric IDs. Reconstruct display proofs against the requested revision.
pub(crate) mod compile;
mod delta;
use crate::{
    Ground,
    algebra::{Key, MAX_PROOF_STEPS, PROOF_LIMIT, Plan, Rows, Step},
    join::{Condition, visit_seeded},
    reason::{Fault, fact_id},
    view::View,
};
use compile::Query;
pub use delta::Delta;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

pub type Row = [Ground; 3];
type Result<T> = std::result::Result<T, Fault>;
fn err(s: impl Into<String>) -> Fault {
    Fault::new("J001", s)
}

#[derive(Default)]
pub struct Changes {
    pub added: BTreeSet<Key>,
    pub removed: BTreeSet<Key>,
    pub evidence: BTreeSet<Key>,
    pub inserted_witnesses: usize,
    pub deleted_witnesses: usize,
    pub facts: Delta,
}

#[derive(Default, Clone)]
struct Index {
    keys: BTreeMap<Key, BTreeSet<Rc<Key>>>,
    uses: HashMap<Row, BTreeSet<Rc<Key>>>,
    counts: BTreeMap<Key, usize>,
    size: usize,
}

pub struct Watch {
    view: Rc<View>,
    plan: Plan,
    query: Rc<Query>,
    index: Index,
    changes: Changes,
}

impl Watch {
    pub fn new(view: Rc<View>, plan: Plan, by: &[String]) -> Result<Self> {
        if view.supports().is_none() || view.is_canonical() {
            return Err(err("watch requires a tracked, uncanonicalized snapshot"));
        }
        let query = Rc::new(Query::compile(&plan, by)?);
        let mut watch = Self {
            view,
            plan,
            query,
            index: Index::default(),
            changes: Changes::default(),
        };
        watch.search(None)?;
        watch.changes.added = std::mem::take(&mut watch.changes.evidence);
        Ok(watch)
    }
    pub fn view(&self) -> &View {
        &self.view
    }
    pub fn columns(&self) -> &[String] {
        &self.plan.columns
    }
    pub fn counts(&self) -> &BTreeMap<Key, usize> {
        &self.index.counts
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &Key> {
        self.index.keys.keys()
    }
    pub fn witness_count(&self) -> usize {
        self.index.size
    }
    pub fn changes(&self) -> &Changes {
        &self.changes
    }
    fn key(&self, a: &[Ground]) -> Key {
        a[..self.plan.columns.len()].to_vec()
    }
    fn group(&self, key: &[Ground]) -> Key {
        self.query.group.iter().map(|&i| key[i].clone()).collect()
    }

    fn insert(&mut self, a: Key) -> Result<()> {
        let key = self.key(&a);
        let group = self.group(&key);
        let witnesses = self.index.keys.entry(key.clone()).or_default();
        let a = Rc::new(a);
        if !witnesses.insert(a.clone()) {
            return Ok(());
        }
        self.changes.evidence.insert(key);
        if witnesses.len() == 1 {
            *self.index.counts.entry(group).or_default() += 1;
        }
        self.index.size += 1;
        self.changes.inserted_witnesses += 1;
        if self
            .index
            .size
            .saturating_mul(self.query.atoms.len().max(self.query.slots))
            > MAX_PROOF_STEPS
        {
            return Err(err(PROOF_LIMIT));
        }
        for atom in &self.query.atoms {
            self.index
                .uses
                .entry(atom.ground(&a))
                .or_default()
                .insert(a.clone());
        }
        Ok(())
    }
    fn delete(&mut self, a: &Key) {
        let key = self.key(a);
        let group = self.group(&key);
        let witnesses = self.index.keys.get_mut(&key).unwrap();
        witnesses.remove(a);
        if witnesses.is_empty() {
            self.index.keys.remove(&key);
            let count = self.index.counts.get_mut(&group).unwrap();
            *count -= 1;
            if *count == 0 {
                self.index.counts.remove(&group);
            }
        }
        self.changes.evidence.insert(key);
        self.index.size -= 1;
        self.changes.deleted_witnesses += 1;
        for atom in &self.query.atoms {
            let row = atom.ground(a);
            if let Some(users) = self.index.uses.get_mut(&row) {
                users.remove(a);
                if users.is_empty() {
                    self.index.uses.remove(&row);
                }
            }
        }
    }
    fn search(&mut self, added: Option<&BTreeSet<Row>>) -> Result<()> {
        let view = self.view.clone();
        let query = self.query.clone();
        let graph = &view.graph;
        let conditions: Vec<_> = query
            .atoms
            .iter()
            .map(|a| Condition::for_ports(&a.subject, &a.predicate, &a.object, &graph.terms))
            .collect();
        let mut visit = |anchor| {
            let mut result = Ok(());
            visit_seeded(
                graph,
                &conditions,
                vec![None; query.slots],
                anchor,
                |binding| {
                    let values = binding
                        .iter()
                        .map(|v| graph.terms.value(v.unwrap()).clone())
                        .collect();
                    result = self.insert(values);
                    result.is_ok()
                },
            );
            result
        };
        match added {
            None => visit(None)?,
            Some(delta) => {
                for row in delta {
                    let triple = row.each_ref().map(|v| graph.terms.lookup(v).unwrap());
                    for (i, atom) in query.atoms.iter().enumerate() {
                        if matches!(&row[1],Ground::Iri(p) if p==&atom.predicate) {
                            visit(Some((i, triple)))?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Deletions do no join work. Each newly admitted fact is an anchor in
    /// the post-edit index. Deduplicate assignments that used several anchors.
    pub fn advance(&self, view: Rc<View>) -> Result<Self> {
        let delta = Delta::between(&self.view, &view)?;
        let mut next = Self {
            view,
            plan: self.plan.clone(),
            query: self.query.clone(),
            index: self.index.clone(),
            changes: Changes::default(),
        };
        for row in &delta.deleted {
            if let Some(users) = next.index.uses.remove(row) {
                for a in users {
                    next.delete(&a);
                }
            }
        }
        if !delta.inserted.is_empty() {
            next.search(Some(&delta.inserted))?;
        }
        for row in &delta.evidence {
            if let Some(users) = next.index.uses.get(row) {
                for a in users {
                    next.changes.evidence.insert(next.key(a));
                }
            }
        }
        for key in std::mem::take(&mut next.changes.evidence) {
            match (
                self.index.keys.contains_key(&key),
                next.index.keys.contains_key(&key),
            ) {
                (false, true) => {
                    next.changes.added.insert(key);
                }
                (true, false) => {
                    next.changes.removed.insert(key);
                }
                (true, true) => {
                    next.changes.evidence.insert(key);
                }
                _ => (),
            }
        }
        next.changes.facts = delta;
        Ok(next)
    }

    /// Materialize display traces on demand, using current fact IDs.
    pub fn rows(&self) -> Rows {
        let view = &self.view;
        let graph = &view.graph;
        let query = &self.query;
        let mut rows = Rows::new(self.plan.columns.clone());
        rows.predicates
            .extend(query.atoms.iter().map(|t| t.predicate.clone()));
        if view.profile == crate::reason::Regime::Subclass
            && rows
                .predicates
                .iter()
                .any(|p| p.as_str() == oxrdf::vocab::rdf::TYPE.as_str())
        {
            rows.predicates.insert(std::sync::Arc::new(
                oxrdf::vocab::rdfs::SUB_CLASS_OF.into_owned(),
            ));
        }
        for (key, witnesses) in &self.index.keys {
            for a in witnesses {
                let proof = query
                    .bodies
                    .iter()
                    .map(|body| {
                        let derivations: Vec<_> = query.atoms[body.atoms.clone()]
                            .iter()
                            .map(|atom| {
                                let row = atom.ground(a).map(|t| graph.terms.lookup(&t).unwrap());
                                view.trace(vec![fact_id(graph, &row).unwrap()])
                            })
                            .collect();
                        Rc::new(Step::Body {
                            site: body.site.clone(),
                            snapshot: view.identity().into(),
                            terms: body
                                .slots
                                .iter()
                                .map(|(k, &s)| (k.clone(), a[s].clone()))
                                .collect(),
                            paths: derivations.iter().map(|t| t.assertions()).collect(),
                            derivations,
                            checks: vec![],
                            unproven: vec![],
                        })
                    })
                    .collect();
                rows.keys.entry(key.clone()).or_default().push(proof);
            }
        }
        rows
    }

    /// A separate saturation and the ordinary M3 plan evaluator. Compare the
    /// whole support graph plus every public and private assignment.
    pub fn verify(&self) -> Result<()> {
        self.verified_rows().map(|_| ())
    }

    /// Return the independently rebuilt result so a consumer can compare
    /// its own rendering against the reference as well.
    pub fn verified_rows(&self) -> Result<Rows> {
        let v = &self.view;
        let fresh = View::tracked(
            v.data.clone(),
            v.profile,
            v.name.clone(),
            v.complete.clone(),
        )?;
        if !Delta::between(v, &fresh)?.is_empty() {
            return Err(err("support graph differs from clean saturation"));
        }
        let expected = fresh.evaluate(&self.plan)?;
        let mut counts = BTreeMap::new();
        for key in expected.keys.keys() {
            *counts.entry(self.group(key)).or_default() += 1;
        }
        if self.index.counts != counts
            || self.index.size != expected.witness_count()
            || bindings(&self.rows()) != bindings(&expected)
        {
            return Err(err(
                "maintained keys, witnesses or counts differ from clean evaluation",
            ));
        }
        Ok(expected)
    }
}

type Bindings = BTreeMap<Key, Vec<Vec<BTreeMap<String, Ground>>>>;
fn bindings(rows: &Rows) -> Bindings {
    rows.keys
        .iter()
        .map(|(key, proofs)| {
            let mut witnesses: Vec<_> = proofs
                .iter()
                .map(|proof| {
                    proof
                        .iter()
                        .map(|s| match s.as_ref() {
                            Step::Body { terms, .. } => terms.clone(),
                            _ => unreachable!("positive fragment"),
                        })
                        .collect()
                })
                .collect();
            witnesses.sort();
            (key.clone(), witnesses)
        })
        .collect()
}
