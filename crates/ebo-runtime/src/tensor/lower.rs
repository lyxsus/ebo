//! Recognize a two-edge positive graph pattern with one hidden join key.
//! Reuse watch compilation so hidden slots have identical scope in both plans.
use super::{Algebra, Axis, LIMIT, Permission, Relation, Result, View, err, limit};
use crate::{
    algebra::Plan,
    incremental::compile::{Atom, Query},
};
use ebo_core::Port;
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

fn shape(query: &Query, columns: usize) -> Result<[(&str, bool); 2]> {
    if columns != 2 || query.slots != 3 || query.atoms.len() != 2 {
        return Err(err(
            "lower needs two public columns, two atoms and one shared hidden key",
        ));
    }
    Ok([edge(&query.atoms, 0, 2)?, edge(&query.atoms, 2, 1)?])
}

impl Relation {
    pub(crate) fn check_watched_features(watch: &crate::incremental::Watch) -> Result<()> {
        shape(watch.positive()?.0, watch.columns().len()).map(|_| ())
    }

    /// One assignment per private key. Probe only authorized public cells.
    /// The normal two-edge lowering remains the independent reference.
    pub(crate) fn watched_counts(
        watch: &crate::incremental::Watch,
        rows: Axis,
        cols: Axis,
    ) -> Result<Self> {
        let (query, index) = watch.positive()?;
        shape(query, watch.columns().len())?;
        let view = watch.view();
        let rows = rows.in_view(view)?;
        let cols = cols.in_view(view)?;
        if rows.keys().len().saturating_mul(cols.keys().len()) > LIMIT {
            return Err(limit("watched feature request exceeds the cell budget"));
        }
        let mut entries = Vec::new();
        for (i, reviewer) in rows.keys().iter().enumerate() {
            for (j, topic) in cols.keys().iter().enumerate() {
                if let Some(proofs) = index.get([reviewer.clone(), topic.clone()].as_slice()) {
                    entries.push(((i, j), proofs.size() as u64));
                }
            }
        }
        Self::new(rows, Some(cols), Algebra::Natural, entries)
    }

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
        let (left, right, _) = Self::factors(view, plan, rows, cols)?;
        left.contract(&right, algebra, permission)
    }

    pub(crate) fn factors(
        view: &View,
        plan: &Plan,
        rows: Axis,
        cols: Axis,
    ) -> Result<(Self, Self, String)> {
        let query = Query::compile(plan, &[])?;
        let edges = shape(&query, plan.columns.len())?;
        let [(a, reverse_a), (b, reverse_b)] = edges;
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
        // Preserve the ordered predicates and edge directions of this
        // contraction, independent of the spelling of its private variable.
        Ok((left, right, crate::execution::digest(&edges)))
    }
}
