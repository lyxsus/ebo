use crate::{Observation, Revision, join::visit};
use oxrdf::vocab::{rdf, rdfs};
use rdfx_core::{Iri, Port, Profile};
use std::sync::Arc;

/// Values follow the pattern's slot order. Paths follow source atom order.
/// Each path names raw assertion ordinals within one pinned observation.
#[derive(Clone)]
pub struct Witness {
    revision: Arc<Revision>,
    pub values: Vec<Iri>,
    pub paths: Vec<Vec<usize>>,
}

impl Observation {
    /// Restrict the join by key before walking any explanation paths.
    pub fn explain(&self, key: &[Iri]) -> Vec<Witness> {
        let rev = &self.revision;
        let pattern = rev.request.pattern();
        let mut witnesses = Vec::new();
        visit(&rev.graph, pattern, &rev.conditions, Some(key), |env| {
            let values = env
                .iter()
                .map(|id| rev.graph.terms.name(id.unwrap()).clone())
                .collect();
            let paths = rev
                .conditions
                .iter()
                .map(|atom| rev.paths.path(&rev.graph, atom.ground(env)))
                .collect();
            witnesses.push(Witness {
                revision: rev.clone(),
                values,
                paths,
            });
        });
        witnesses.sort_unstable_by(|a, b| a.values.cmp(&b.values));
        witnesses
    }

    /// Replay one claim from raw assertions, independently of indexes,
    /// inferred memberships and join order. This checks soundness of a body
    /// witness. Completeness of the answer set and hints are separate checks.
    pub fn verify(&self, key: &[Iri], witness: &Witness) -> bool {
        let pattern = self.request().pattern();
        if !Arc::ptr_eq(&self.revision, &witness.revision)
            || pattern.variables().len() != witness.values.len()
            || pattern.atoms().len() != witness.paths.len()
            || pattern.columns().len() != key.len()
            || pattern
                .columns()
                .iter()
                .zip(key)
                .any(|(c, term)| &witness.values[c.slot.value] != term)
        {
            return false;
        }
        let matches = |port: &Port, actual: &Iri| match port {
            Port::Constant(expected) => matches!(expected,crate::Ground::Iri(i) if i==actual),
            Port::Slot(slot) => &witness.values[*slot] == actual,
        };
        for (atom, path) in pattern.atoms().iter().zip(&witness.paths) {
            let Some((&start, edges)) = path.split_first() else {
                return false;
            };
            let Some([s, p, mut object]) = self.occurrence(start) else {
                return false;
            };
            if !matches(&atom.subject.value, s) || p != &atom.predicate.value {
                return false;
            }
            for &step in edges {
                if self.request().snapshot().profile.value != Profile::Subclass
                    || p.as_str() != rdf::TYPE.as_str()
                {
                    return false;
                }
                let Some([child, edge, parent]) = self.occurrence(step) else {
                    return false;
                };
                if child != object || edge.as_str() != rdfs::SUB_CLASS_OF.as_str() {
                    return false;
                }
                object = parent;
            }
            if !matches(&atom.object.value, object) {
                return false;
            }
        }
        true
    }
}
