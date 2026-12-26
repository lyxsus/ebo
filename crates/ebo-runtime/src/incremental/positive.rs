//! Positive joins use a reverse index over complete assignments, including
//! private slots. Repeated uses of the same fact contribute one assignment.
use super::*;
use crate::algebra::{Matches, Shape};
use ebo_core::Port;

// Both the top-level indexes and each potentially high-fanout bucket
// share their unchanged paths. A snapshot never borrows mutable state.
#[derive(Default, Clone)]
pub(super) struct Index {
    pub keys: Assignments,
    uses: rpds::HashTrieMap<Row, Witnesses>,
    counts: rpds::RedBlackTreeMap<Key, usize>,
    pub size: usize,
}

pub(super) struct Positive {
    pub view: Rc<View>,
    pub plan: Plan,
    pub query: Rc<Query>,
    pub index: Rc<Index>,
    pub changes: Changes,
    dense_counts: std::cell::OnceCell<BTreeMap<Key, usize>>,
    /// The bodies of the query in this view, once a proof is needed.
    shapes: std::cell::OnceCell<Vec<Rc<Shape>>>,
}

impl Positive {
    pub fn new(view: Rc<View>, plan: Plan, by: &[String]) -> Result<Self> {
        let query = Rc::new(Query::compile(&plan, by)?);
        let mut watch = Self {
            view,
            plan,
            query,
            index: Rc::default(),
            changes: Changes::default(),
            dense_counts: Default::default(),
            shapes: Default::default(),
        };
        watch.search(None)?;
        watch.changes.added = std::mem::take(&mut watch.changes.evidence);
        Ok(watch)
    }
    fn key(&self, a: &[Ground]) -> Key {
        a[..self.plan.columns.len()].to_vec()
    }
    pub fn group(&self, key: &[Ground]) -> Key {
        self.query.group.iter().map(|&i| key[i].clone()).collect()
    }

    pub fn counts(&self) -> &BTreeMap<Key, usize> {
        self.dense_counts.get_or_init(|| {
            self.index
                .counts
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect()
        })
    }
    fn insert(&mut self, a: Key) -> Result<()> {
        let key = self.key(&a);
        let group = self.group(&key);
        let index = Rc::make_mut(&mut self.index);
        let a = Rc::new(a);
        if let Some(witnesses) = index.keys.get_mut(&key) {
            if witnesses.contains(&a) {
                return Ok(());
            }
            witnesses.insert_mut(a.clone());
        } else {
            index
                .keys
                .insert_mut(key.clone(), Witnesses::new().insert(a.clone()));
            if let Some(n) = index.counts.get_mut(&group) {
                *n += 1;
            } else {
                index.counts.insert_mut(group, 1);
            }
        }
        self.changes.evidence.insert(key);
        index.size += 1;
        self.changes.inserted_witnesses += 1;
        if index
            .size
            .saturating_mul(self.query.atoms.len().max(self.query.slots))
            > MAX_PROOF_STEPS
        {
            return Err(err(PROOF_LIMIT));
        }
        for atom in &self.query.atoms {
            let row = atom.ground(&a);
            if let Some(users) = index.uses.get_mut(&row) {
                users.insert_mut(a.clone())
            } else {
                index
                    .uses
                    .insert_mut(row, Witnesses::new().insert(a.clone()));
            }
        }
        Ok(())
    }
    fn delete(&mut self, a: &Key) {
        let key = self.key(a);
        let group = self.group(&key);
        let index = Rc::make_mut(&mut self.index);
        let witnesses = index.keys.get_mut(&key).unwrap();
        witnesses.remove_mut(a);
        if witnesses.is_empty() {
            index.keys.remove_mut(&key);
            let count = index.counts.get_mut(&group).unwrap();
            *count -= 1;
            if *count == 0 {
                index.counts.remove_mut(&group);
            }
        }
        self.changes.evidence.insert(key);
        index.size -= 1;
        self.changes.deleted_witnesses += 1;
        for atom in &self.query.atoms {
            let row = atom.ground(a);
            if let Some(users) = index.uses.get_mut(&row) {
                users.remove_mut(a);
                if users.is_empty() {
                    index.uses.remove_mut(&row);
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
    pub fn advance(&self, view: Rc<View>, delta: &Delta) -> Result<Self> {
        let mut next = Self {
            view,
            plan: self.plan.clone(),
            query: self.query.clone(),
            index: self.index.clone(),
            changes: Changes::default(),
            dense_counts: Default::default(),
            shapes: Default::default(),
        };
        for row in &delta.deleted {
            // Share the old bucket while removing its assignments.
            if let Some(users) = next.index.uses.get(row).cloned() {
                Rc::make_mut(&mut next.index).uses.remove_mut(row);
                for a in &users {
                    next.delete(a);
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
        Ok(next)
    }

    pub fn predicates(&self) -> BTreeSet<ebo_core::Iri> {
        let mut predicates: BTreeSet<_> = self
            .query
            .atoms
            .iter()
            .map(|a| a.predicate.clone())
            .collect();
        if self.view.profile == crate::reason::Regime::Subclass
            && predicates
                .iter()
                .any(|p| p.as_str() == oxrdf::vocab::rdf::TYPE.as_str())
        {
            predicates.insert(std::sync::Arc::new(
                oxrdf::vocab::rdfs::SUB_CLASS_OF.into_owned(),
            ));
        }
        predicates
    }
    pub fn body(&self, id: usize, assignment: &Key) -> Step {
        let graph = &self.view.graph;
        let body = &self.query.bodies[id];
        let facts = self.query.atoms[body.atoms.clone()]
            .iter()
            .map(|atom| {
                let row = atom
                    .ground(assignment)
                    .map(|t| graph.terms.lookup(&t).unwrap());
                fact_id(graph, &row).unwrap() as u32
            })
            .collect();
        Step::Body {
            matches: Rc::new(Matches::new(self.shape(id), facts)),
            row: 0,
        }
    }

    fn shape(&self, id: usize) -> Rc<Shape> {
        let shapes = self.shapes.get_or_init(|| {
            let bodies = self.query.bodies.iter().map(|body| {
                let atoms = &self.query.atoms[body.atoms.clone()];
                let holds = |port: &Port, slot| matches!(port, Port::Slot(s) if *s == slot);
                let variables = body.slots.iter().map(|(name, &slot)| {
                    let place = atoms.iter().enumerate().find_map(|(i, atom)| {
                        if holds(&atom.subject, slot) {
                            Some((i, 0))
                        } else {
                            holds(&atom.object, slot).then_some((i, 2))
                        }
                    });
                    let (atom, position) = place.expect("range-restricted pattern");
                    (name.clone(), atom, position)
                });
                self.view
                    .shape(&body.site, atoms.len(), variables.collect())
            });
            bodies.collect()
        });
        shapes[id].clone()
    }
    pub(super) fn proofs(&self, witnesses: &Witnesses) -> Vec<crate::algebra::Proof> {
        witnesses
            .iter()
            .map(|a| {
                (0..self.query.bodies.len())
                    .map(|i| self.body(i, a))
                    .collect()
            })
            .collect()
    }
    pub fn rows(&self, selected: Option<&Key>) -> Rows {
        let mut rows = Rows::new(self.plan.columns.clone());
        rows.predicates = self.predicates();
        let mut found = BTreeMap::new();
        let mut insert = |key: &Key, witnesses: &Witnesses| {
            found.insert(key.clone(), self.proofs(witnesses));
        };
        if let Some(key) = selected {
            if let Some(witnesses) = self.index.keys.get(key) {
                insert(key, witnesses);
            }
        } else {
            for (key, witnesses) in &self.index.keys {
                insert(key, witnesses);
            }
        }
        rows.keys = found.into();
        rows
    }
}
