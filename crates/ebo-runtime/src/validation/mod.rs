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
    validate_selected(view, shapes, None)
}

pub(crate) fn validate_selected(
    view: &View,
    shapes: &View,
    requested: Option<&std::collections::BTreeSet<Ground>>,
) -> Result<Report> {
    let mut budget = Budget(1 << 20);
    let program = compile::compile(shapes, &mut budget)?;
    evaluate::run(view, shapes, &program, requested, &mut budget)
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
    MinInclusive(i128),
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

pub(crate) fn direct_fields(view: &View) -> Result<Vec<DirectField>> {
    use crate::{datatype, types::Type};
    let mut budget = Budget(1 << 20);
    let program = compile::compile(view, &mut budget)?;
    let mut fields = vec![];
    let unsupported = || {
        Fault::new(
            "V002",
            "typed projection supports direct class targets and simple property constraints; use validate(data, shapes) for the full graph",
        )
    };
    for shape in program.values().filter(|s| s.active) {
        for (_, target, node) in &shape.targets {
            let Ground::Iri(class) = node else {
                return Err(unsupported());
            };
            if target != "targetClass" {
                return Err(unsupported());
            }
            for edge in &shape.rules {
                budget.charge(1)?;
                if !matches!(edge.test, Test::Property) {
                    return Err(unsupported());
                }
                let prop = program.get(&edge.parameter).ok_or_else(unsupported)?;
                if !prop.active {
                    continue;
                }
                let Some((_, Ground::Iri(predicate), path::Path::Predicate(_))) = &prop.path else {
                    return Err(unsupported());
                };
                let mut f = DirectField {
                    class: class.clone(),
                    predicate: predicate.clone(),
                    min: 0,
                    max: None,
                    ty: Type::Primitive("Term"),
                    minimum: None,
                    label: None,
                    order: None,
                };
                for rule in &prop.rules {
                    match &rule.test {
                        Test::Count { min: true, limit } => f.min = *limit,
                        Test::Count { min: false, limit } => f.max = Some(*limit),
                        Test::MinInclusive(n) => f.minimum = Some(*n),
                        Test::Class | Test::Datatype | Test::Kind => {
                            let Ground::Iri(i) = &rule.parameter else {
                                return Err(unsupported());
                            };
                            let ty = match i.as_str() {
                                "http://www.w3.org/2001/XMLSchema#integer" => {
                                    Type::Primitive("Int")
                                }
                                "http://www.w3.org/2001/XMLSchema#string" => {
                                    Type::Primitive("String")
                                }
                                "http://www.w3.org/2001/XMLSchema#boolean" => {
                                    Type::Primitive("Bool")
                                }
                                "http://www.w3.org/ns/shacl#IRI" => Type::Primitive("IRI"),
                                _ if matches!(rule.test, Test::Class) => Type::Class(i.clone()),
                                _ if matches!(rule.test, Test::Datatype) => {
                                    Type::Datatype(i.clone())
                                }
                                _ => return Err(unsupported()),
                            };
                            f.ty = if f.ty == Type::Primitive("Term") {
                                ty
                            } else {
                                Type::Both(f.ty.into(), ty.into())
                            };
                        }
                        _ => return Err(unsupported()),
                    }
                }
                let annotation = |key: &str| {
                    objects(view, &edge.parameter, key)
                        .into_iter()
                        .filter_map(|(_, v)| datatype::literal(&v).map(|l| l.value().to_owned()))
                        .min()
                };
                f.label = annotation("name");
                f.order = annotation("order").and_then(|v| v.parse().ok());
                fields.push(f);
            }
        }
    }
    Ok(fields)
}
