use crate::graph::{Graph, Id, Index, Terms, Triple};
use rdfx_core::{Iri, Pattern, Port};
use std::slice;

#[derive(Clone, Copy)]
enum Argument {
    Slot(usize),
    Fixed(Id),
}

type Bindings = [Option<Id>];

impl Argument {
    fn compile(port: &Port, terms: &Terms) -> Self {
        match port {
            Port::Slot(slot) => Self::Slot(*slot),
            Port::Constant(term) => Self::Fixed(terms.lookup(term).unwrap_or(Id::MAX)),
        }
    }

    fn get(self, bindings: &Bindings) -> Option<Id> {
        match self {
            Self::Slot(i) => bindings[i],
            Self::Fixed(id) => Some(id),
        }
    }

    fn bind(self, value: Id, bindings: &mut Bindings, changes: &mut Vec<usize>) -> bool {
        if let Some(existing) = self.get(bindings) {
            return existing == value;
        }
        if let Self::Slot(i) = self {
            bindings[i] = Some(value);
            changes.push(i);
        }
        true
    }
}

pub(crate) struct Condition {
    subject: Argument,
    predicate: Id,
    object: Argument,
}

impl Condition {
    pub fn compile(pattern: &Pattern, terms: &Terms) -> Vec<Self> {
        pattern
            .atoms()
            .iter()
            .map(|atom| Self {
                subject: Argument::compile(&atom.subject.value, terms),
                predicate: terms.id(&atom.predicate.value).unwrap_or(Id::MAX),
                object: Argument::compile(&atom.object.value, terms),
            })
            .collect()
    }

    fn candidates<'a>(&self, index: &'a Index, bindings: &Bindings) -> &'a [Triple] {
        index.bucket(
            self.subject.get(bindings),
            self.predicate,
            self.object.get(bindings),
        )
    }

    pub fn ground(&self, bindings: &Bindings) -> Triple {
        [
            self.subject.get(bindings).unwrap(),
            self.predicate,
            self.object.get(bindings).unwrap(),
        ]
    }
}

struct Frame<'a> {
    condition: usize,
    remaining: slice::Iter<'a, Triple>,
    checkpoint: usize,
}

/// Enumerate complete assignments. The pending conditions and the current
/// assignment are shared by the search stack, including for long flat bodies.
pub(crate) fn visit(
    graph: &Graph,
    pattern: &Pattern,
    conditions: &[Condition],
    key: Option<&[Iri]>,
    mut emit: impl FnMut(&Bindings),
) {
    visit_while(graph, pattern, conditions, key, |row| {
        emit(row);
        true
    })
}

pub(crate) fn visit_while(
    graph: &Graph,
    pattern: &Pattern,
    conditions: &[Condition],
    key: Option<&[Iri]>,
    mut emit: impl FnMut(&Bindings) -> bool,
) {
    let mut bindings = vec![None; pattern.variables().len()];
    if let Some(key) = key {
        if key.len() != pattern.columns().len() {
            return;
        }
        for (column, term) in pattern.columns().iter().zip(key) {
            let Some(id) = graph.terms.id(term) else {
                return;
            };
            bindings[column.slot.value] = Some(id);
        }
    }
    let mut changes = Vec::new();
    let mut pending: Vec<usize> = (0..conditions.len()).collect();
    let mut stack = Vec::new();
    loop {
        if pending.is_empty() {
            if !emit(&bindings) {
                return;
            }
        } else {
            let (position, _) = pending
                .iter()
                .enumerate()
                .min_by_key(|&(_, &i)| (conditions[i].candidates(&graph.index, &bindings).len(), i))
                .unwrap();
            let condition = pending.swap_remove(position);
            stack.push(Frame {
                condition,
                remaining: conditions[condition]
                    .candidates(&graph.index, &bindings)
                    .iter(),
                checkpoint: changes.len(),
            });
        }
        loop {
            let Some(frame) = stack.last_mut() else {
                return;
            };
            for i in changes.drain(frame.checkpoint..) {
                bindings[i] = None;
            }
            if let Some(&[s, _, o]) = frame.remaining.next() {
                let atom = &conditions[frame.condition];
                // A fresh binding on the left is already visible on the
                // right, including within a single "?x p ?x" condition.
                if atom.subject.bind(s, &mut bindings, &mut changes)
                    && atom.object.bind(o, &mut bindings, &mut changes)
                {
                    break;
                }
            } else {
                pending.push(frame.condition);
                stack.pop();
            }
        }
    }
}
