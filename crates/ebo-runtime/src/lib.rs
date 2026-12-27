//! Ebo query execution. A checked M1 observation accepts a single graph.
//! M3 evaluates linked modules over explicitly selected dataset snapshots.
//! Neither API supplies implicit graph or network authority.
pub mod algebra;
pub mod archive;
mod capability;
pub mod compiler;
mod datatype;
pub mod discovery;
pub mod distributed;
mod entailment;
mod evidence;
pub mod exact;
pub mod exchange;
pub mod execution;
mod graph;
pub mod incremental;
mod inference;
pub mod interactive;
mod join;
pub mod lang;
pub mod lean;
pub mod logic;
pub mod memory;
pub mod neural;
pub mod obligation;
pub mod program;
pub mod proof;
pub mod rdf;
pub mod reactive;
pub mod reason;
pub mod representation;
pub mod self_host;
pub mod skill;
pub mod static_check;
pub mod store;
pub mod syntax_graph;
pub mod tensor;
pub mod types;
pub mod validation;
pub mod view;

use ebo_core::{Iri, Key, Request};
use ebo_syntax::Diagnostic;
use graph::{Graph, Support};
use inference::Paths;
use join::{Condition, visit};
use std::{collections::HashSet, io, sync::Arc};

pub use ebo_core::Ground;
pub use evidence::Witness;

struct Revision {
    request: Request,
    graph: Graph,
    conditions: Vec<Condition>,
    paths: Paths,
}

/// An unmet hint, indexed by projected row and public column in this result.
/// The row remains available for inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unproven {
    pub row: usize,
    pub column: usize,
}

pub struct Observation {
    revision: Arc<Revision>,
    keys: Vec<Key>,
    witness_count: usize,
    unproven: Vec<Unproven>,
}

/// Only the host can map a requested resource name to bytes. There is no
/// implicit fallback to the filesystem or network.
pub fn observe(
    request: &Request,
    read: impl FnOnce(&str) -> io::Result<Vec<u8>>,
) -> Result<Observation, Diagnostic> {
    let dep = &request.snapshot().resource;
    let bytes = read(&dep.value).map_err(|e| Diagnostic {
        code: "E001",
        range: dep.range,
        message: format!("cannot read {:?} ({e})", dep.value),
    })?;
    Observation::from_turtle(request, &bytes)
}

impl Observation {
    /// A successful load creates a new revision even for identical bytes.
    pub fn from_turtle(request: &Request, bytes: &[u8]) -> Result<Self, Diagnostic> {
        let dep = &request.snapshot().resource;
        let mut graph = Graph::read(bytes).map_err(|message| Diagnostic {
            code: "E002",
            range: dep.range,
            message: format!("{:?} {message}", dep.value),
        })?;
        let pattern = request.pattern();
        let paths = Paths::build(&mut graph, pattern, request.snapshot().profile.value);
        let conditions = Condition::compile(pattern, &graph.terms);
        let mut distinct = HashSet::new();
        let mut witness_count = 0;
        visit(&graph, pattern, &conditions, None, |env| {
            witness_count += 1;
            let key: Vec<_> = pattern
                .columns()
                .iter()
                .map(|c| env[c.slot.value].unwrap())
                .collect();
            distinct.insert(key);
        });
        let mut keys: Vec<Key> = distinct
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|id| graph.terms.name(id).clone())
                    .collect()
            })
            .collect();
        keys.sort_unstable();

        let mut unproven = Vec::new();
        for (column, output) in pattern.columns().iter().enumerate() {
            if let Some(hint) = &output.hint {
                let class = graph.terms.id(&hint.value);
                for (row, key) in keys.iter().enumerate() {
                    let subject = graph.terms.id(&key[column]).unwrap();
                    if class.is_none_or(|c| {
                        graph.index.support(&[subject, graph.rdf_type, c]).is_none()
                    }) {
                        unproven.push(Unproven { row, column });
                    }
                }
            }
        }
        let revision = Arc::new(Revision {
            request: request.clone(),
            graph,
            conditions,
            paths,
        });
        Ok(Self {
            revision,
            keys,
            witness_count,
            unproven,
        })
    }

    pub fn request(&self) -> &Request {
        &self.revision.request
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// Count complete bindings before projection, regardless of proof multiplicity.
    pub fn witness_count(&self) -> usize {
        self.witness_count
    }

    pub fn unproven(&self) -> &[Unproven] {
        &self.unproven
    }

    /// Raw assertion by zero-based parser emission ordinal.
    pub fn occurrence(&self, ordinal: usize) -> Option<[&Iri; 3]> {
        self.revision.graph.occurrence(ordinal)
    }

    /// All occurrences of the same asserted triple in this revision.
    pub fn origins(&self, ordinal: usize) -> Option<&[usize]> {
        let graph = &self.revision.graph;
        match graph.index.support(graph.occurrences.get(ordinal)?)? {
            Support::Asserted(indices) => Some(indices),
            _ => None,
        }
    }
}

#[cfg(feature = "decoder-profile")]
pub mod decoder_profile;

/// One ordinary positional group with a leading type witness and a direct occurrence.
fn inferred_parameter(
    program: &ebo_modules::Program,
    b: &ebo_modules::Binding,
    supplied: usize,
) -> Option<String> {
    let mut groups = b
        .statement
        .children()
        .filter(|n| n.kind() == ebo_syntax::Kind::Parameters);
    let group = groups.next()?;
    if groups.next().is_some() || supplied == 0 || group.children().count() != supplied + 1 {
        return None;
    }
    let mut params = group.children();
    let first = params.next()?;
    let name = first.first_token()?.text().to_owned();
    let ty = first.first_child()?.first_child()?;
    let arg = params.next()?.first_child()?.first_child()?;
    (program.native(b.owner, &ty).as_deref() == Some("Type")
        && arg.kind() == ebo_syntax::Kind::Reference
        && arg.text() == name.as_str())
    .then_some(name)
}

pub mod artifact;
