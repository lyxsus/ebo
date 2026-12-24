//! The host side of `shacl.ebo`. It hands the program the
//! facts of both views and reads its answer back, turning fact numbers into
//! traces.
use super::{Branch, DirectField, Report, Result, SH, Target, Violation};
use crate::{
    Ground, datatype,
    program::{Value, fast::Shipped},
    reason::Fault,
    self_host::library,
    view::View,
};
use oxrdf::vocab::xsd;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

const SOURCE: &str = include_str!("shacl.ebo");

/// Linked once per thread. The file is part of the build.
fn program() -> Rc<Shipped> {
    thread_local! {
        static LINKED: Rc<Shipped> = Rc::new(Shipped::new(
            library("shacl.ebo", SOURCE).expect("embedded SHACL links"),
        ));
    }
    LINKED.with(Rc::clone)
}

fn call(name: &str, arguments: Vec<Value>) -> Result<Value> {
    program()
        .evaluate(name, arguments)
        .map_err(|problem| Fault::new("V003", format!("validation stopped: {}", problem.message)))
}

fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn term(value: &Ground) -> Value {
    match value {
        Ground::Iri(iri) => Value::Iri(iri.clone()),
        other => Value::Term(other.clone()),
    }
}

/// The text that orders terms as `Ground` does, IRIs first.
fn key(value: &Ground) -> Value {
    let rank = match value {
        Ground::Iri(_) => '0',
        Ground::Other(_) => '1',
    };
    Value::String(format!("{rank}{}", value.text()).into())
}

fn rows(view: &View) -> Value {
    let rows = view.indexed_facts().map(|(id, fact)| {
        let [s, p, o] = fact.triple;
        record([
            ("subject", term(s)),
            ("predicate", term(p)),
            ("object", term(o)),
            ("subjectKey", key(s)),
            ("predicateKey", key(p)),
            ("objectKey", key(o)),
            ("id", Value::Integer(id as i64)),
        ])
    });
    Value::List(rows.collect())
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    let Value::Record(fields) = value else {
        panic!("expected a record with {name}");
    };
    fields
        .get(name)
        .unwrap_or_else(|| panic!("expected a field {name}"))
}
fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    let Value::List(items) = field(value, name) else {
        panic!("expected a list in {name}");
    };
    items
}
fn optional(value: &Value, name: &str) -> Option<Ground> {
    match field(value, name) {
        Value::Null => None,
        other => Some(other.as_ground().expect("an RDF term")),
    }
}
fn ground(value: &Value, name: &str) -> Ground {
    optional(value, name).unwrap_or_else(|| panic!("expected a term in {name}"))
}
fn grounds(value: &Value, name: &str) -> Vec<Ground> {
    list(value, name)
        .iter()
        .map(|item| item.as_ground().expect("an RDF term"))
        .collect()
}
fn string(value: &Value, name: &str) -> String {
    let Value::String(text) = field(value, name) else {
        panic!("expected a string in {name}");
    };
    text.to_string()
}
fn boolean(value: &Value, name: &str) -> bool {
    matches!(field(value, name), Value::Bool(true))
}
fn number(value: &Ground) -> Option<i128> {
    datatype::literal(value)?.value().parse().ok()
}
fn ids(value: &Value, name: &str) -> Vec<usize> {
    list(value, name)
        .iter()
        .map(|item| match item {
            Value::Integer(id) => *id as usize,
            _ => panic!("expected a fact number in {name}"),
        })
        .collect()
}

/// A malformed, recursive or unimplemented constraint must never be reported
/// as a pass, so the first error replaces the whole answer.
fn accepted(answer: &Value) -> Result<()> {
    let Some(error) = list(answer, "errors").first() else {
        return Ok(());
    };
    let code = match string(error, "code").as_str() {
        "V001" => "V001",
        "V002" => "V002",
        _ => "V003",
    };
    Err(Fault::new(code, string(error, "message")))
}

pub(crate) fn validate(
    view: &View,
    shapes: &View,
    requested: Option<&BTreeSet<Ground>>,
) -> Result<Report> {
    let wanted = requested.into_iter().flatten().map(term).collect();
    let answer = call(
        "check",
        vec![
            rows(view),
            rows(shapes),
            Value::Bool(requested.is_some()),
            Value::List(wanted),
        ],
    )?;
    accepted(&answer)?;
    let targets = list(&answer, "targets").iter().map(|t| Target {
        shape: ground(t, "shape"),
        focus: ground(t, "focus"),
        conforms: boolean(t, "conforms"),
        selection: shapes.trace(ids(t, "selection")),
        evidence: view.trace(ids(t, "evidence")),
    });
    let results = list(&answer, "results").iter().map(|v| {
        let path = optional(v, "path");
        let branches = list(v, "branches").iter().map(|b| Branch {
            shape: ground(b, "shape"),
            value: ground(b, "value"),
            conforms: boolean(b, "conforms"),
            evidence: view.trace(ids(b, "evidence")),
            problems: list(b, "problems")
                .iter()
                .map(|problem| match problem {
                    Value::String(text) => text.to_string(),
                    _ => panic!("expected a message"),
                })
                .collect(),
        });
        Violation {
            focus: ground(v, "focus"),
            path_text: path.is_some().then(|| string(v, "pathText")),
            path_definition: path
                .is_some()
                .then(|| shapes.trace(ids(v, "pathDefinition"))),
            path,
            shape: ground(v, "shape"),
            component: ground(v, "component").text().to_owned(),
            severity: ground(v, "severity"),
            value: optional(v, "value"),
            values: grounds(v, "values"),
            parameter: ground(v, "parameter"),
            message: string(v, "message"),
            messages: grounds(v, "messages"),
            count: optional(v, "count")
                .and_then(|n| number(&n))
                .map(|n| n as usize),
            branches: branches.collect(),
            source: shapes.trace(ids(v, "source")),
            evidence: view.trace(ids(v, "evidence")),
        }
    });
    Ok(Report {
        view: view.identity().to_owned(),
        shapes: shapes.identity().to_owned(),
        targets: targets.collect(),
        results: results.collect(),
    })
}

/// The first spelling of an annotation on a property shape.
fn annotation(view: &View, shape: &Ground, local: &str) -> Option<String> {
    view.edges(Some(shape), &format!("{SH}{local}"), None)
        .filter_map(|(_, fact)| datatype::literal(fact.triple[2]))
        .map(|literal| literal.value().to_owned())
        .min()
}

pub(crate) fn direct_fields(view: &View) -> Result<Vec<DirectField>> {
    use crate::types::Type;
    let answer = call("shapes", vec![rows(view)])?;
    accepted(&answer)?;
    let unsupported = || {
        Fault::new(
            "V002",
            "typed projection supports direct class targets and simple property constraints; use validate(data, shapes) for the full graph",
        )
    };
    let shapes = list(&answer, "shapes");
    let by_id: BTreeMap<Ground, &Value> = shapes.iter().map(|s| (ground(s, "id"), s)).collect();
    let mut fields = vec![];
    for shape in shapes.iter().filter(|s| boolean(s, "active")) {
        for target in list(shape, "targets") {
            let Ground::Iri(class) = ground(target, "value") else {
                return Err(unsupported());
            };
            if string(target, "name") != "targetClass" {
                return Err(unsupported());
            }
            for edge in list(shape, "rules") {
                if string(edge, "name") != "property" {
                    return Err(unsupported());
                }
                let id = ground(edge, "parameter");
                let property = by_id.get(&id).ok_or_else(unsupported)?;
                if !boolean(property, "active") {
                    continue;
                }
                if !boolean(property, "hasPath") {
                    return Err(unsupported());
                }
                let path = field(property, "path");
                if string(path, "op") != "predicate" {
                    return Err(unsupported());
                }
                let Ground::Iri(predicate) = ground(path, "iri") else {
                    return Err(unsupported());
                };
                let mut f = DirectField {
                    class: class.clone(),
                    predicate,
                    min: 0,
                    max: None,
                    ty: Type::Primitive("Term"),
                    minimum: None,
                    label: annotation(view, &id, "name"),
                    order: annotation(view, &id, "order").and_then(|v| v.parse().ok()),
                };
                for rule in list(property, "rules") {
                    let parameter = ground(rule, "parameter");
                    let count = || {
                        number(&parameter)
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or_else(unsupported)
                    };
                    match string(rule, "name").as_str() {
                        "minCount" => f.min = count()?,
                        "maxCount" => f.max = Some(count()?),
                        "minInclusive" => {
                            f.minimum = Some(number(&parameter).ok_or_else(|| {
                                Fault::new(
                                    "V002",
                                    "sh:minInclusive requires an integer in the i128 range",
                                )
                            })?)
                        }
                        kind @ ("class" | "datatype" | "nodeKind") => {
                            let Ground::Iri(i) = &parameter else {
                                return Err(unsupported());
                            };
                            let ty = if i.as_str() == xsd::INTEGER.as_str() {
                                Type::Primitive("Int")
                            } else if i.as_str() == xsd::STRING.as_str() {
                                Type::Primitive("String")
                            } else if i.as_str() == xsd::BOOLEAN.as_str() {
                                Type::Primitive("Bool")
                            } else if i.as_str().strip_prefix(SH) == Some("IRI") {
                                Type::Primitive("IRI")
                            } else if kind == "class" {
                                Type::Class(i.clone())
                            } else if kind == "datatype" {
                                Type::Datatype(i.clone())
                            } else {
                                return Err(unsupported());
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
                fields.push(f);
            }
        }
    }
    Ok(fields)
}
