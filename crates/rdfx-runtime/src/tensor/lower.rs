//! Recognize a two-edge positive graph pattern with one hidden join key.
//! Reuse watch compilation so hidden slots have identical scope in both plans.
use super::{Algebra, Axis, LIMIT, Permission, Relation, Result, View, err, limit};
use crate::{
    algebra::Plan,
    incremental::compile::{Atom, Query},
};
use rdfx_core::Port;
use std::collections::BTreeSet;

fn edge(atoms: &[Atom], from: usize, to: usize) -> Result<(&str, bool)> {
    for atom in atoms {
        if let (Port::Slot(a), Port::Slot(b)) = (&atom.subject, &atom.object) {
            if (*a, *b) == (from, to) {
                return Ok((atom.predicate.as_str(), false));
            }
            if (*a, *b) == (to, from) {
                return Ok((atom.predicate.as_str(), true));
            }
        }
    }
    Err(err(
        "each atom must connect one output to the same private slot",
    ))
}

fn incidence(
    view: &View,
    predicate: &str,
    reversed: bool,
    left: Axis,
    right: Axis,
) -> Result<Relation> {
    if reversed {
        Relation::incidence(view, predicate, right, left)?.transpose()
    } else {
        Relation::incidence(view, predicate, left, right)
    }
}

impl Relation {
    /// Return the submatrix requested by the two ordered public axes. No
    /// caller-supplied list can truncate the private axis.
    pub fn lower(
        view: &View,
        plan: &Plan,
        rows: Axis,
        cols: Axis,
        algebra: Algebra,
        permission: Permission,
    ) -> Result<Self> {
        let query = Query::compile(plan, &[])?;
        if plan.columns.len() != 2 || query.slots != 3 || query.atoms.len() != 2 {
            return Err(err(
                "lower needs two public columns, two atoms and one shared hidden key",
            ));
        }
        let (a, reverse_a) = edge(&query.atoms, 0, 2)?;
        let (b, reverse_b) = edge(&query.atoms, 2, 1)?;
        let mut via = BTreeSet::new();
        for key in rows.keys() {
            let (s, o, index) = if reverse_a {
                (None, Some(key), 0)
            } else {
                (Some(key), None, 2)
            };
            for (_, fact) in view.edges(s, a, o) {
                via.insert(fact.triple[index].clone());
                if via.len() > LIMIT {
                    return Err(limit("shared axis exceeds the key budget"));
                }
            }
        }
        let via = Axis::new("private", via.into_iter().collect(), view.identity())?;
        let left = incidence(view, a, reverse_a, rows, via.clone())?;
        let right = incidence(view, b, reverse_b, via, cols)?;
        left.contract(&right, algebra, permission)
    }
}
