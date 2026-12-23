//! SHACL Core fragment, written in Ebo in `shacl.ebo`. It validates the shapes
//! before enumerating targets, even if the selected data graph is empty.
mod report;
mod shacl;

use crate::{
    Ground,
    reason::{Fault, Trace},
    view::View,
};

const SH: &str = "http://www.w3.org/ns/shacl#";
type Result<T> = std::result::Result<T, Fault>;

/// One target assignment including the reason it was selected.
#[derive(Debug)]
pub struct Target {
    pub shape: Ground,
    pub focus: Ground,
    pub conforms: bool,
    pub selection: Trace,
    pub evidence: Trace,
}

#[derive(Debug)]
pub struct Branch {
    pub shape: Ground,
    pub value: Ground,
    pub conforms: bool,
    pub evidence: Trace,
    pub problems: Vec<String>,
}

/// Constraint parameters, observed set and proof inputs remain separate.
/// An absent path has an empty value set and no invented sh:value.
#[derive(Debug)]
pub struct Violation {
    pub focus: Ground,
    pub path: Option<Ground>,
    pub path_text: Option<String>,
    // Only the path's defining triples should travel in the portable report.
    path_definition: Option<Trace>,
    pub shape: Ground,
    pub component: String,
    pub severity: Ground,
    pub value: Option<Ground>,
    pub values: Vec<Ground>,
    pub parameter: Ground,
    pub message: String,
    /// The shape’s original sh:message terms, including language tags.
    pub messages: Vec<Ground>,
    pub count: Option<usize>,
    pub branches: Vec<Branch>,
    pub source: Trace,
    pub evidence: Trace,
}

#[derive(Debug)]
pub struct Report {
    pub view: String,
    pub shapes: String,
    pub targets: Vec<Target>,
    pub results: Vec<Violation>,
}

impl Report {
    pub fn conforms(&self) -> bool {
        self.results.is_empty()
    }
}

/// Conformance is a value. An invalid or unsupported shapes graph, or
/// an incomplete computation, instead returns a diagnostic.
pub fn validate(view: &View, shapes: &View) -> Result<Report> {
    validate_selected(view, shapes, None)
}

pub(crate) use shacl::{direct_fields, validate as validate_selected};

/// A direct property projection of a compiled SHACL program. Keep the original
/// graph for full validation. Never interpret an unsupported test as success.
pub(crate) struct DirectField {
    pub class: ebo_core::Iri,
    pub predicate: ebo_core::Iri,
    pub min: usize,
    pub max: Option<usize>,
    pub ty: crate::types::Type,
    pub label: Option<String>,
    pub order: Option<i64>,
    pub minimum: Option<i128>,
}
