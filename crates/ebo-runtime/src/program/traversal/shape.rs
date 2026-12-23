//! Named graph views use demand-driven field contracts. A reference to the
//! enclosing shape is resolved only when a concrete path takes that step.
use super::{Bounds, Engine, Env, Ground, Issue, Relation, Status, Traversal, Value};
use crate::{algebra::Step, types::Type, view::View};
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
    pub(super) target: Option<Iri>,
    fields: BTreeMap<String, Field>,
}
#[derive(Clone)]
struct Field {
    resolved: Option<Type>,
    label: Option<String>,
    order: Option<i64>,
    minimum: Option<i128>,
    env: Env,
    predicate: Iri,
    expected: Node,
    derived: Option<Node>,
    bounds: Bounds,
}
pub(super) struct FieldContract {
    minimum: Option<i128>,
    pub bounds: Bounds,
    pub shape: Option<Rc<Shape>>,
    ty: Option<Type>,
    pub list: bool,
    site: String,
}

impl Shape {
    pub(super) fn presentation(&self, key: &str) -> (Option<i64>, String) {
        let f = &self.fields[key];
        (f.order, f.label.clone().unwrap_or_else(|| key.into()))
    }
    pub fn fields(&self) -> impl Iterator<Item = (&str, &Iri, Bounds)> {
        self.fields
            .iter()
            .map(|(k, v)| (k.as_str(), &v.predicate, v.bounds))
    }
    fn contract(&self, engine: &mut Engine<'_>, field: &Field) -> Result<FieldContract> {
        let env = &field.env;
        if let Some(ty) = &field.resolved {
            return Ok(FieldContract {
                minimum: field.minimum,
                ty: Some(ty.clone()),
                bounds: field.bounds,
                shape: None,
                list: false,
                site: field.predicate.to_string(),
            });
        }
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
            minimum: field.minimum,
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
                    resolved: None,
                    minimum: None,
                    order: None,
                    label: None,
                    env: env.clone(),
                    predicate,
                    expected,
                    derived,
                    bounds,
                },
            );
        }
        Ok(Value::Shape(Rc::new(Shape {
            target: None,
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
        let (relation, contract) =
            self.selection(env, node, path.shape.as_ref(), Some(&path.view), key, iri)?;
        self.follow(env, node, path, &relation, contract)
    }

    /// The relationship that one member name stands for on a path.
    pub(super) fn selection(
        &mut self,
        env: &Env,
        node: &Node,
        shape: Option<&Rc<Shape>>,
        view: Option<&View>,
        key: &str,
        iri: Option<Iri>,
    ) -> Result<(Rc<Relation>, Option<FieldContract>)> {
        if let Some(shape) = shape {
            let resolved = if let Some(p) = &iri {
                shape.fields.values().find(|f| f.predicate == *p)
            } else {
                shape.fields.get(key)
            };
            if let Some(field) = resolved {
                let mut contract = shape.contract(self, field)?;
                if let Some(Type::Class(class)) = &contract.ty
                    && !contract.list
                    && let Some(view) = view
                    && let Some(schema) = &view.schema
                {
                    contract.shape = schema
                        .for_class(view, class)
                        .map_err(|s| self.error(env, node, "G003", s))?;
                }
                let relation = if let Some(derived) = &field.derived {
                    let v = self.eval(&field.env, derived)?;
                    self.relationship(&field.env, derived, v)?
                } else {
                    Rc::new(Relation::edge(field.predicate.clone(), [None, None]))
                };
                return Ok((relation, Some(contract)));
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
        Ok((Rc::new(Relation::edge(predicate, [None, None])), None))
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
                if field.ty.is_none() {
                    continue;
                }
            }
            let Some(ty) = &field.ty else { continue };
            let values = if field.list {
                result.read_list(&term)
            } else {
                vec![term]
            };
            for value in values {
                if let Some(n) = field.minimum
                    && crate::datatype::literal(&value)
                        .and_then(|l| l.value().parse::<i128>().ok())
                        .is_none_or(|v| v < n)
                {
                    result.require(
                        Issue::Invalid,
                        format!("{} must be at least {n}", value.text()),
                    );
                }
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
        let proof = Step::given(
            "RDF list".into(),
            view.scope(),
            BTreeMap::new(),
            traces,
            vec![],
        );
        for alternative in self.keys.get_mut(head).unwrap() {
            alternative.push(proof.clone())
        }
        values
    }
}

pub(crate) struct Schema {
    pub(super) instance: usize,
    pub graph: Rc<crate::view::Data>,
    targets: BTreeMap<Iri, Rc<Shape>>,
}

impl Shape {
    pub(in crate::program) fn conjoin(&self, other: &Shape) -> std::result::Result<Shape, String> {
        let mut out = self.clone();
        out.target = None;
        for (name, field) in &other.fields {
            let Some(previous) = out.fields.get_mut(name) else {
                out.fields.insert(name.clone(), field.clone());
                continue;
            };
            if previous.predicate != field.predicate
                || previous.derived.is_some()
                || field.derived.is_some()
            {
                return Err(format!("conflicting definitions for {name}"));
            }
            previous.bounds = intersection(previous.bounds, field.bounds);
            previous.minimum = previous.minimum.max(field.minimum);
            previous.order = previous.order.into_iter().chain(field.order).min();
            previous.label = previous
                .label
                .take()
                .into_iter()
                .chain(field.label.clone())
                .min();
            match (&previous.resolved, &field.resolved) {
                (Some(a), Some(b)) if a != b => {
                    if *a == Type::Primitive("Term") {
                        previous.resolved = Some(b.clone())
                    } else if *b != Type::Primitive("Term") {
                        if matches!((a, b), (Type::Primitive(_), Type::Primitive(_))) {
                            previous.bounds.max = Some(0);
                        }
                        previous.resolved = Some(Type::Both(a.clone().into(), b.clone().into()));
                    }
                }
                (None, None)
                    if previous.env.instance != field.env.instance
                        || previous.expected.to_string() != field.expected.to_string() =>
                {
                    return Err(format!("incompatible unresolved contracts for {name}"));
                }
                _ => {}
            }
            if previous.bounds.max.is_some_and(|n| n < previous.bounds.min) {
                return Err(format!("impossible field {name}"));
            }
        }
        Ok(out)
    }
}

impl Schema {
    pub(in crate::program) fn for_class(
        &self,
        view: &crate::view::View,
        class: &Iri,
    ) -> std::result::Result<Option<Rc<Shape>>, String> {
        let mut classes = BTreeSet::from([class.clone()]);
        if view.profile != crate::reason::Regime::None {
            for fact in view.facts() {
                if let [Ground::Iri(child), Ground::Iri(p), Ground::Iri(parent)] = &fact.triple
                    && child == class
                    && *p.as_ref() == oxrdf::vocab::rdfs::SUB_CLASS_OF
                {
                    classes.insert(parent.clone());
                }
            }
        }
        let mut out: Option<Rc<Shape>> = None;
        for c in classes {
            if let Some(s) = self.targets.get(&c) {
                out = Some(if let Some(prev) = out {
                    Rc::new(prev.conjoin(s)?)
                } else {
                    s.clone()
                });
            }
        }
        if let Some(shape) = &mut out {
            Rc::make_mut(shape).target = Some(class.clone())
        }
        Ok(out)
    }
}

impl Engine<'_> {
    pub(in crate::program) fn schema_graph(&mut self, instance: usize) -> Result<Value> {
        use std::fmt::Write;
        if let Some(s) = self.schemas.iter().find(|s| s.instance == instance) {
            return Ok(Value::Graph(s.graph.clone()));
        }
        let env = Env {
            instance,
            ..Default::default()
        };
        let module = self.program.module(self.module_of(instance));
        let mut text = String::from(
            "@prefix sh: <http://www.w3.org/ns/shacl#> .\n@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n",
        );
        let mut targets: BTreeMap<Iri, Rc<Shape>> = BTreeMap::new();
        for (i, decl) in module
            .statements
            .iter()
            .filter(|s| s.kind() == Kind::TargetShape)
            .enumerate()
        {
            self.check_schema_source(&env, decl)?;
            let class = self.rdf(&env, &decl.first_child().unwrap())?;
            let body = decl.last_child().unwrap();
            let Value::Shape(shape) = self.eval(&env, &body)? else {
                return Err(self.error(&env, &body, "G003", "target requires a structural shape"));
            };
            writeln!(text, "_:s{i} a sh:NodeShape ; sh:targetClass {class} .").unwrap();
            for field in shape.fields.values() {
                let c = shape.contract(self, field)?;
                let bad = || {
                    self.error(&field.env,&field.expected,"G003","unsupported SHACL field. Use a direct String, Bool, Int, IRI or class property")
                };
                if c.list || field.derived.is_some() {
                    return Err(bad());
                }
                let requirement = match c.ty {
                    Some(Type::Primitive("String")) => "sh:datatype xsd:string".into(),
                    Some(Type::Primitive("Bool")) => "sh:datatype xsd:boolean".into(),
                    Some(Type::Primitive("Int")) => "sh:datatype xsd:integer".into(),
                    Some(Type::Primitive("IRI")) => "sh:nodeKind sh:IRI".into(),
                    Some(Type::Class(class)) => format!("sh:class {class}"),
                    _ => return Err(bad()),
                };
                let upper = c
                    .bounds
                    .max
                    .map(|n| format!(" ; sh:maxCount {n}"))
                    .unwrap_or_default();
                writeln!(
                    text,
                    "_:s{i} sh:property [ sh:path {} ; {requirement} ; sh:minCount {}{upper} ] .",
                    field.predicate, c.bounds.min
                )
                .unwrap();
            }
            let shape = if let Some(prev) = targets.get(&class) {
                Rc::new(
                    prev.conjoin(&shape)
                        .map_err(|msg| self.error(&env, decl, "G003", msg))?,
                )
            } else {
                shape
            };
            targets.insert(class, shape);
        }
        let graph = Rc::new(
            crate::view::Data::load(
                &format!("{}#schema.ttl", module.source.resource_iri),
                text.as_bytes(),
            )
            .map_err(|e| self.error(&env, &module.root, "G003", e))?,
        );
        self.schemas.push(Rc::new(Schema {
            instance,
            graph: graph.clone(),
            targets,
        }));
        Ok(Value::Graph(graph))
    }
}

impl Shape {
    pub(in crate::program) fn record_type(
        &self,
        e: &mut Engine<'_>,
        env: &Env,
        node: &Node,
    ) -> Result<Type> {
        let mut fields = vec![];
        for field in self.fields.values() {
            let c = self.contract(e, field)?;
            if c.list
                || field.derived.is_some()
                || c.bounds.min > 1
                || !matches!(c.bounds.max, None | Some(1))
            {
                return Err(e.error(
                    env,
                    node,
                    "G003",
                    "not representable by a direct structural field",
                ));
            }
            fields.push(crate::types::Field {
                predicate: field.predicate.clone(),
                expected: c
                    .ty
                    .ok_or_else(|| e.error(env, node, "G003", "expected direct type"))?,
                required: c.bounds.min == 1,
                many: c.bounds.max.is_none(),
            });
        }
        fields.sort_by(|a, b| a.predicate.cmp(&b.predicate));
        Ok(Type::Record(fields.into()))
    }
}

impl Engine<'_> {
    pub(in crate::program) fn external_schema(
        &self,
        env: &Env,
        node: &Node,
        graph: Rc<crate::view::Data>,
    ) -> Result<Rc<Schema>> {
        let view = crate::view::View::new(
            graph.clone(),
            crate::reason::Regime::None,
            oxrdf::GraphName::DefaultGraph,
            Default::default(),
        )
        .map_err(|e| self.fault(env, node, e))?;
        let mut targets: BTreeMap<Iri, Rc<Shape>> = BTreeMap::new();
        for f in crate::validation::direct_fields(&view).map_err(|e| self.fault(env, node, e))? {
            let key = f
                .predicate
                .as_str()
                .rsplit(['#', '/', ':'])
                .next()
                .unwrap()
                .to_owned();
            if key.is_empty() || f.max.is_some_and(|max| max < f.min) {
                return Err(self.error(env, node, "G003", "empty name or impossible bounds"));
            }
            let field = Field {
                env: env.clone(),
                expected: node.clone(),
                derived: None,
                predicate: f.predicate,
                bounds: Bounds {
                    min: f.min,
                    max: f.max,
                },
                resolved: Some(f.ty),
                order: f.order,
                label: f.label,
                minimum: f.minimum,
            };
            let mut s = Shape {
                target: None,
                fields: [(key, field)].into(),
            };
            if let Some(prev) = targets.get(&f.class) {
                s = prev
                    .conjoin(&s)
                    .map_err(|msg| self.error(env, node, "G003", msg))?
            }
            targets.insert(f.class, Rc::new(s));
        }
        Ok(Rc::new(Schema {
            instance: env.instance,
            graph,
            targets,
        }))
    }
}

fn intersection(a: Bounds, b: Bounds) -> Bounds {
    Bounds {
        min: a.min.max(b.min),
        max: a.max.into_iter().chain(b.max).min(),
    }
}

impl Engine<'_> {
    // Target declarations describe a finite schema. Never invoke user code
    // or an arbitrary host operation to discover that schema.
    fn check_schema_source(&self, env: &Env, node: &Node) -> Result<()> {
        use ebo_modules::{KindOfBinding, Target};
        let mut todo = vec![(self.module_of(env.instance), node.clone())];
        let mut seen = BTreeSet::new();
        while let Some((owner, root)) = todo.pop() {
            for n in root.descendants() {
                let bad = || {
                    self.program.module(owner).source.error(
                        "G003",
                        n.text_range(),
                        "expected a static targeted shape or conjunction of direct shapes",
                    )
                };
                match n.kind() {
                    Kind::TargetShape | Kind::Shape | Kind::Group | Kind::Literal => {}
                    Kind::ShapeField if n.children().count() == 2 => {}
                    Kind::Binary if n.children_with_tokens().any(|t| t.kind() == Kind::Amp) => {}
                    Kind::Call
                        if self
                            .program
                            .native(owner, &n.first_child().unwrap())
                            .as_deref()
                            == Some("Cardinality") => {}
                    Kind::Reference => {
                        if let Ok(Target::Declaration(id)) = self.program.resolve_expr(owner, &n) {
                            let binding = self.program.binding(id);
                            if binding.kind != KindOfBinding::Value {
                                return Err(bad());
                            }
                            if seen.insert(id) {
                                todo.push((binding.owner, binding.body().ok_or_else(bad)?))
                            }
                        }
                    }
                    _ => return Err(bad()),
                }
            }
        }
        Ok(())
    }
}

#[test]
fn direct_field_intersection_matches_every_four_value_set() {
    let mut contracts = vec![];
    for min in 0..=3 {
        for max in min..=4 {
            for mask in 1u8..=7 {
                contracts.push((
                    Bounds {
                        min,
                        max: Some(max),
                    },
                    mask,
                ))
            }
        }
    }
    let accepts = |b: Bounds, mask: u8, set: u8| {
        let count = set.count_ones() as usize;
        count >= b.min
            && count <= b.max.unwrap()
            && [1, 2, 4, 1]
                .iter()
                .enumerate()
                .all(|(i, bit)| set & (1 << i) == 0 || mask & bit != 0)
    };
    let mut empty_only = 0;
    let mut checked = 0;
    for &(a, x) in &contracts {
        for &(b, y) in &contracts {
            let merged = intersection(a, b);
            if x & y == 0 && accepts(merged, x & y, 0) {
                empty_only += 1
            }
            for set in 0..16 {
                assert_eq!(
                    accepts(merged, x & y, set),
                    accepts(a, x, set) && accepts(b, y, set)
                );
                checked += 1;
            }
        }
    }
    assert_eq!((checked, empty_only), (153664, 300));
}
