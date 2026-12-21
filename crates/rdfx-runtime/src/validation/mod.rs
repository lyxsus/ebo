//! SHACL Core fragment. Validate the shapes before enumerating targets,
//! even if the selected data graph is empty. Shape traversal has no effects.
mod compile;
mod evaluate;
mod path;
mod report;

use crate::{
    Ground,
    reason::{Fault, Trace},
    view::View,
};
use std::collections::BTreeMap;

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
    let mut budget = Budget(1 << 20);
    let program = compile::compile(shapes, &mut budget)?;
    evaluate::run(view, shapes, &program, &mut budget)
}

struct Budget(usize);
impl Budget {
    fn charge(&mut self, n: usize) -> Result<()> {
        self.0 = self.0.checked_sub(n).ok_or_else(|| {
            Fault::new(
                "V003",
                "validation budget exceeded. Narrow the target set, path or shape nesting",
            )
        })?;
        Ok(())
    }
}

fn ill(node: &Ground, message: impl std::fmt::Display) -> Fault {
    Fault::new(
        "V001",
        format!("malformed shapes graph at {} ({message})", node.text()),
    )
}

fn objects(graph: &View, node: &Ground, local: &str) -> Vec<(usize, Ground)> {
    graph
        .edges(Some(node), &format!("{SH}{local}"), None)
        .map(|(id, f)| (id, f.triple[2].clone()))
        .collect()
}
fn one(graph: &View, node: &Ground, local: &str) -> Result<Option<(usize, Ground)>> {
    let mut values = objects(graph, node, local);
    if values.len() > 1 {
        return Err(ill(node, format!("expected at most one sh:{local}")));
    }
    Ok(values.pop())
}

struct Shape {
    active: bool,
    path: Option<(Vec<usize>, Ground, path::Path)>,
    targets: Vec<(Vec<usize>, String, Ground)>,
    severity: Ground,
    messages: Vec<Ground>,
    metadata: Vec<usize>,
    rules: Vec<Constraint>,
}

struct Constraint {
    source: Vec<usize>,
    parameter: Ground,
    component: &'static str,
    test: Test,
}

enum Test {
    Count {
        min: bool,
        limit: usize,
    },
    Class,
    Kind,
    Datatype,
    HasValue,
    In(std::collections::BTreeSet<Ground>),
    Property,
    Qualified {
        min: bool,
        limit: usize,
        shape: Ground,
        siblings: Vec<Ground>,
    },
    Logical(&'static str, Vec<Ground>),
}

impl Test {
    fn children<'a>(&'a self, parameter: &'a Ground) -> Vec<&'a Ground> {
        match self {
            Self::Property => vec![parameter],
            Self::Logical(_, shapes) => shapes.iter().collect(),
            Self::Qualified {
                shape, siblings, ..
            } => std::iter::once(shape).chain(siblings).collect(),
            _ => Vec::new(),
        }
    }
}

type Shapes = BTreeMap<Ground, Shape>;
