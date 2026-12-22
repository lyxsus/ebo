//! Named graph views use demand-driven field contracts. A reference to the
//! enclosing shape is resolved only when a concrete path takes that step.
use super::{Bounds, Engine, Env, Ground, Issue, Relation, Status, Traversal, Value};
use crate::{algebra::Step, types::Type};
use ebo_core::Iri;
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use oxrdf::vocab::rdf;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone)]
pub struct Shape {
    env: Env,
    fields: BTreeMap<String, Field>,
}
#[derive(Clone)]
struct Field {
    predicate: Iri,
    expected: Node,
    derived: Option<Node>,
    bounds: Bounds,
}
pub(super) struct FieldContract {
    pub bounds: Bounds,
    pub shape: Option<Rc<Shape>>,
    ty: Option<Type>,
    list: bool,
    site: String,
}

impl Shape {
    pub fn fields(&self) -> impl Iterator<Item = (&str, &Iri, Bounds)> {
        self.fields
            .iter()
            .map(|(k, v)| (k.as_str(), &v.predicate, v.bounds))
    }
    fn contract(&self, engine: &mut Engine<'_>, field: &Field) -> Result<FieldContract> {
        let env = &self.env;
        let mut expected = field.expected.clone();
        let list = expected.kind() == Kind::Call
            && engine
                .native_name(env, &expected.first_child().unwrap())
                .as_deref()
                == Some("List");
        if list {
            if expected.children().count() != 2 {
                return Err(engine.error(env, &expected, "G003", "List requires one item type"));
            }
            expected = expected.last_child().unwrap()
        }
        let (shape, ty) = if matches!(
            expected.kind(),
            Kind::Reference | Kind::Lookup | Kind::Select | Kind::Shape | Kind::Group
        ) {
            match engine.eval(env, &expected)? {
                Value::Shape(s) if !list => (Some(s), None),
                v => (None, Some(engine.as_type(env, &expected, v)?)),
            }
        } else {
            (None, Some(engine.type_expr(env, &expected)?))
        };
        Ok(FieldContract {
            bounds: field.bounds,
            shape,
            ty,
            list,
            site: engine.site(env, &expected),
        })
    }
}

impl Engine<'_> {
    pub(in crate::program) fn shape(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let mut fields = BTreeMap::new();
        let mut predicates = BTreeSet::new();
        for field in node.children() {
            let mut children = field.children();
            let property = children.next().unwrap();
            let predicate = self.rdf(env, &property)?;
            let label = property.first_token().unwrap();
            let key = if label.kind() == Kind::Iri {
                predicate.as_str()
            } else {
                label.text().rsplit("::").next().unwrap()
            }
            .to_string();
            let mut expected = children.next().unwrap();
            let derived = children.next();
            let suffix = field.children_with_tokens().find_map(|e| {
                matches!(e.kind(), Kind::Question | Kind::Star | Kind::Plus).then_some(e.kind())
            });
            let bounds = if expected.kind() == Kind::Call
                && self
                    .native_name(env, &expected.first_child().unwrap())
                    .as_deref()
                    == Some("Cardinality")
            {
                if suffix.is_some() || expected.children().count() != 4 {
                    return Err(self.error(
                        env,
                        &expected,
                        "G003",
                        "use Cardinality(Type, min, max) without another multiplier",
                    ));
                }
                let args = expected.children().skip(1).collect::<Vec<_>>();
                let bound = |n: &Node| -> Result<usize> {
                    if n.kind() == Kind::Literal
                        && let Ok(n) = n.to_string().parse::<usize>()
                    {
                        return Ok(n);
                    }
                    Err(self.error(env, n, "G003", "expected a nonnegative cardinality literal"))
                };
                let min = bound(&args[1])?;
                let max = bound(&args[2])?;
                if min > max {
                    return Err(self.error(
                        env,
                        &expected,
                        "G003",
                        "cardinality minimum exceeds maximum",
                    ));
                }
                expected = args[0].clone();
                Bounds {
                    min,
                    max: Some(max),
                }
            } else {
                match suffix {
                    Some(Kind::Question) => Bounds {
                        min: 0,
                        max: Some(1),
                    },
                    Some(Kind::Star) => Bounds::MANY,
                    Some(Kind::Plus) => Bounds { min: 1, max: None },
                    _ => Bounds::ONE,
                }
            };
            if !predicates.insert(predicate.clone()) || fields.contains_key(&key) {
                return Err(self.error(
                    env,
                    &property,
                    "G003",
                    format!("duplicate shape field {key}"),
                ));
            }
            fields.insert(
                key,
                Field {
                    predicate,
                    expected,
                    derived,
                    bounds,
                },
            );
        }
        Ok(Value::Shape(Rc::new(Shape {
            env: env.clone(),
            fields,
        })))
    }

    pub(in crate::program) fn path_member(
        &mut self,
        env: &Env,
        node: &Node,
        path: &Traversal,
        key: &str,
        iri: Option<Iri>,
    ) -> Result<Value> {
        if let Some(shape) = &path.shape {
            let resolved = if let Some(p) = &iri {
                shape.fields.values().find(|f| f.predicate == *p)
            } else {
                shape.fields.get(key)
            };
            if let Some(field) = resolved {
                let contract = shape.contract(self, field)?;
                let relation = if let Some(derived) = &field.derived {
                    let v = self.eval(&shape.env, derived)?;
                    self.relationship(&shape.env, derived, v)?
                } else {
                    Rc::new(Relation::edge(field.predicate.clone(), [None, None]))
                };
                return self.follow(env, node, path, &relation, Some(contract));
            }
            if iri.is_none() {
                return Err(self.error(env, node, "G003", format!("no field {key} in this shape")));
            }
        }
        let predicate = if let Some(p) = iri {
            p
        } else {
            let m = self.program.module(self.module_of(env.instance));
            let ns = m.vocabulary("").ok_or_else(|| {
                self.error(
                    env,
                    node,
                    "R002",
                    "select a predicate with a declared vocabulary or computed IRI",
                )
            })?;
            oxrdf::NamedNode::new(format!("{}{key}", ns.as_str()))
                .map_err(|e| self.error(env, node, "R002", e.to_string()))?
                .into()
        };
        self.follow(
            env,
            node,
            path,
            &Relation::edge(predicate, [None, None]),
            None,
        )
    }

    pub(super) fn check_endpoints(
        &self,
        env: &Env,
        node: &Node,
        result: &mut Traversal,
        field: FieldContract,
    ) -> Result<()> {
        let terms = result.keys.keys().cloned().collect::<Vec<_>>();
        if field.list {
            result.lists = Some(BTreeMap::new())
        }
        for term in terms {
            if field.shape.is_some() {
                if !matches!(term, Ground::Iri(_)) && !term.text().starts_with("_:") {
                    result.require(
                        Issue::Invalid,
                        format!("expected an RDF resource, got {}", term.text()),
                    )
                }
                continue;
            }
            let Some(ty) = &field.ty else { continue };
            let values = if field.list {
                result.read_list(&term)
            } else {
                vec![term]
            };
            for value in values {
                let check = ty
                    .check(
                        Some(&result.view),
                        Some(&value),
                        "RDF term",
                        &result.label,
                        field.site.clone(),
                    )
                    .map_err(|e| self.fault(env, node, e))?;
                match check.status {
                    Status::Established => {}
                    Status::Refuted => result.require(
                        Issue::Invalid,
                        format!("{} must satisfy {ty}", value.text()),
                    ),
                    Status::Unknown => result.require(
                        Issue::Open,
                        format!("need evidence for {} as {ty}", value.text()),
                    ),
                }
                result.checks.push(check);
            }
        }
        Ok(())
    }
}

impl Traversal {
    fn read_list(&mut self, head: &Ground) -> Vec<Ground> {
        let mut at = head.clone();
        let mut seen = BTreeSet::new();
        let mut values = Vec::new();
        let mut traces = Vec::new();
        let view = self.view.clone();
        let links: [Iri; 2] = [
            rdf::FIRST.into_owned().into(),
            rdf::REST.into_owned().into(),
        ];
        while at.text() != rdf::NIL.as_str() {
            if !seen.insert(at.clone()) {
                self.require(Issue::Invalid, "cyclic RDF list");
                return vec![];
            }
            for (part, p) in links.iter().enumerate() {
                if let Some(issue) = self.permitted(p) {
                    self.require(issue, p.as_str());
                    return vec![];
                }
                if !self.closed(p) {
                    self.require(Issue::Open, format!("complete {}", p.as_str()))
                }
                let mut edges = view.edges(Some(&at), p.as_str(), None);
                let first = edges.next();
                let Some((id, fact)) = first else {
                    self.require(
                        if self.closed(p) {
                            Issue::Invalid
                        } else {
                            Issue::Open
                        },
                        format!("missing {p} at {}", at.text()),
                    );
                    return vec![];
                };
                if edges.next().is_some() {
                    self.require(Issue::Invalid, "multiply defined RDF list cell");
                    return vec![];
                }
                traces.push(view.trace(vec![id]));
                if part == 0 {
                    values.push(fact.triple[2].clone())
                } else {
                    at = fact.triple[2].clone()
                }
            }
        }
        self.lists.as_mut().unwrap().insert(
            head.clone(),
            values.iter().map(super::observe::scalar).collect(),
        );
        let proof = Rc::new(Step::Body {
            site: "RDF list".into(),
            snapshot: view.scope(),
            terms: Default::default(),
            paths: traces.iter().map(|t| t.assertions()).collect(),
            derivations: traces,
            checks: vec![],
            unproven: vec![],
        });
        for alternative in self.keys.get_mut(head).unwrap() {
            alternative.push(proof.clone())
        }
        values
    }
}
