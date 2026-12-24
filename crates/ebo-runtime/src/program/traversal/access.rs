use super::super::calls::Args;
use super::{Bounds, Engine, Env, Ground, Relation, Traversal, Value};
use crate::algebra::Step;
use ebo_core::Iri;
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

impl Engine<'_> {
    pub(in crate::program) fn relationship(
        &self,
        env: &Env,
        node: &Node,
        v: Value,
    ) -> Result<Rc<Relation>> {
        match v {
            Value::Relationship(r) => Ok(r),
            Value::Pattern(p) => Relation::pattern(*p)
                .map(Rc::new)
                .map_err(|e| self.error(env, node, "G002", e)),
            _ => Err(self.error(
                env,
                node,
                "G002",
                "expected a finite binary pattern or relationship",
            )),
        }
    }

    pub(in crate::program) fn apply_relation(
        &mut self,
        env: &Env,
        node: &Node,
        rel: &Relation,
        input: Value,
    ) -> Result<Value> {
        if let Value::Question(path) = &input
            && path.path().is_some()
        {
            return self.symbolic_step(env, node, path, rel, None);
        }
        let Value::Traversal(path) = input else {
            return Err(self.error(
                env,
                node,
                "G001",
                "select a subject in a graph before applying a relationship",
            ));
        };
        self.follow(env, node, &path, rel, None)
    }
    pub(in crate::program) fn computed_selector(
        &mut self,
        env: &Env,
        node: &Node,
        base: Value,
        key: Value,
    ) -> Result<Value> {
        if let Value::Question(path) = &base
            && path.path().is_some()
        {
            match key {
                Value::Iri(iri) => return self.symbolic_member(env, node, path, "", Some(iri)),
                Value::Relationship(_) | Value::Pattern(_) => {
                    let r = self.relationship(env, node, key)?;
                    return self.symbolic_step(env, node, path, &r, None);
                }
                _ => (),
            }
        } else if let Value::Traversal(path) = &base {
            match key {
                Value::Iri(iri) => return self.path_member(env, node, path, "", Some(iri)),
                Value::Relationship(_) | Value::Pattern(_) => {
                    let r = self.relationship(env, node, key)?;
                    return self.follow(env, node, path, &r, None);
                }
                _ => (),
            }
        }
        let key = match key {
            Value::String(s) => s,
            Value::Iri(iri) => iri.as_str().into(),
            _ => return Err(self.error(env, node, "M007", "expected a string or IRI selector")),
        };
        if let Value::ResourceRoot(instance, root) = &base
            && let Some(dep) = self
                .program
                .module(self.module_of(*instance))
                .literal_resource(root, &key)
        {
            return Ok(Value::Module(dep));
        }
        // An archive key is opaque data, even when it contains path punctuation.
        let archive = matches!(&base, Value::Module(id) if self.program.module(self.module_of(*id)).source.archive().is_some());
        if key.is_empty() || (!archive && key.contains("::")) {
            return Err(self.error(env, node, "M007", "select one nonempty member at a time"));
        }
        self.member(env, node, base, &key)
    }
    pub(in crate::program) fn project_path(
        &mut self,
        env: &Env,
        node: &Node,
        path: &Traversal,
    ) -> Result<Value> {
        if path.operation.is_some() || path.projection.is_some() || path.lists.is_some() {
            return Err(self.error(
                env,
                node,
                "G001",
                "expected an unprojected graph-bound path",
            ));
        }
        let mut output = BTreeMap::new();
        let fields = node
            .children()
            .filter(|n| n.kind() == Kind::ProjectionItem)
            .collect::<Vec<_>>();
        if fields.len().saturating_mul(path.keys.len()) > crate::algebra::MAX_PROOF_STEPS {
            return Err(self.error(
                env,
                node,
                "G003",
                "projection exceeds the materialization budget",
            ));
        }
        for subject in path.keys.keys() {
            let parent = Value::Traversal(Rc::new(path.restrict(subject)));
            let mut row = BTreeMap::new();
            for item in &fields {
                let mut names = item
                    .children_with_tokens()
                    .filter_map(|t| t.into_token())
                    .filter(|t| matches!(t.kind(), Kind::Name | Kind::Path));
                let label = names.next().unwrap();
                let key = names.next().unwrap_or_else(|| label.clone());
                let mut v = parent.clone();
                for part in key.text().trim_start_matches("::").split("::") {
                    v = self.member(env, item, v, part)?
                }
                if let Some(nested) = item.first_child() {
                    let Value::Traversal(terms) = v else {
                        return Err(self.error(
                            env,
                            item,
                            "G003",
                            "nested fields require a graph path",
                        ));
                    };
                    v = self.project_path(env, &nested, &terms)?;
                }
                row.insert(label.text().to_string(), v);
            }
            output.insert(subject.clone(), row);
        }
        let mut result = path.clone();
        for label in ebo_syntax::labels(node) {
            let k = label.text();
            result.fields.insert(
                k.to_owned(),
                if let Some((_, predicate, _)) = path
                    .shape
                    .as_ref()
                    .and_then(|s| s.fields().find(|(name, _, _)| *name == k))
                {
                    Ground::Iri(predicate.clone())
                } else {
                    self.feature_key(env, node, k)?
                },
            );
        }
        result.projection = Some(output);
        Ok(Value::Traversal(Rc::new(result)))
    }

    fn properties(&mut self, env: &Env, node: &Node) -> Result<BTreeSet<Iri>> {
        let Value::List(values) = self.eval(env, node)? else {
            return Err(self.error(env, node, "G001", "expected a list of predicates"));
        };
        values
            .into_iter()
            .map(|v| match v {
                Value::Iri(p) => Ok(p),
                _ => Err(self.error(env, node, "G001", "expected a predicate IRI")),
            })
            .collect()
    }
    pub(in crate::program) fn traversal_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let xs = &args.positional;
        match name {
            "view" => {
                let target = self.eval(env, &xs[0])?;
                let input = self.eval(env, &xs[1])?;
                if let Value::Question(path) = &input {
                    let mut blocked = BTreeSet::new();
                    for name in ["denied", "unavailable"] {
                        if let Some(n) = args.named.get(name) {
                            blocked.extend(self.properties(env, n)?)
                        }
                    }
                    return self.symbolic_view(env, node, path, target, blocked);
                }
                let Value::Traversal(mut input) = input else {
                    return Err(self.error(
                        env,
                        node,
                        "G001",
                        "bind a subject with graph[iri] or subjects(graph, pattern)",
                    ));
                };
                let path = Rc::make_mut(&mut input);
                path.shape = Some(match target {
                    Value::Shape(shape) => shape,
                    Value::Iri(class) => {
                        let schema = path.view.schema.as_ref().ok_or_else(|| {
                            self.error(
                                env,
                                node,
                                "G003",
                                "select shapes: schema(module) on the snapshot",
                            )
                        })?;
                        schema
                            .for_class(&path.view, &class)
                            .map_err(|e| self.error(env, node, "G003", e))?
                            .ok_or_else(|| {
                                self.error(
                                    env,
                                    node,
                                    "G003",
                                    format!("no selected shape for {class}"),
                                )
                            })?
                    }
                    _ => {
                        return Err(self.error(env, node, "G003", "expected a shape or class IRI"));
                    }
                });
                // These constraints only narrow the observable predicates.
                let access = Rc::make_mut(&mut path.access);
                if let Some(n) = args.named.get("denied") {
                    access.denied.extend(self.properties(env, n)?)
                }
                if let Some(n) = args.named.get("unavailable") {
                    access.unavailable.extend(self.properties(env, n)?)
                }
                Ok(Value::Traversal(input))
            }
            "subjects" => {
                let source = self.eval(env, &xs[0])?;
                let selector = self.eval(env, &xs[1])?;
                if let Value::Question(graph) = &source {
                    let start = self.symbolic_start(env, node, &selector)?;
                    return graph
                        .clone()
                        .start(start)
                        .map(|v| Value::Question(Box::new(v)))
                        .map_err(|e| self.error(env, node, "K001", e));
                }
                let data = match &source {
                    Value::Snapshot(v) => v.clone(),
                    Value::Graph(d) => self.closed_view(env, node, d.clone())?,
                    Value::Module(id) => {
                        let d = self.resource_data(*id)?;
                        self.closed_view(env, node, d)?
                    }
                    _ => {
                        return Err(self.error(
                            env,
                            node,
                            "G001",
                            "subjects requires a resource, graph or snapshot",
                        ));
                    }
                };
                let closed = data.paths_closed || !matches!(source, Value::Snapshot(_));
                let mut keys = BTreeMap::new();
                let mut shape = None;
                let start = if self.symbolic {
                    Some(self.symbolic_start(env, node, &selector)?)
                } else {
                    None
                };
                match selector {
                    Value::Iri(class) => {
                        if let Some(schema) = &data.schema {
                            shape = schema
                                .for_class(&data, &class)
                                .map_err(|e| self.error(env, node, "G003", e))?;
                        }
                        let edges: Vec<_> = data
                            .edges(
                                None,
                                oxrdf::vocab::rdf::TYPE.as_str(),
                                Some(&Ground::Iri(class)),
                            )
                            .collect();
                        let matches = Rc::new(data.facts_as(
                            &self.site(env, node),
                            &[("?subject", 0)],
                            edges.iter().map(|&(i, _)| i as u32).collect(),
                        ));
                        for (row, (_, fact)) in (0..).zip(edges) {
                            let step = Step::Body {
                                matches: matches.clone(),
                                row,
                            };
                            keys.insert(fact.triple[0].clone(), vec![vec![step]]);
                        }
                    }
                    Value::List(items) => {
                        for v in items {
                            let Some(item) = v.as_ground() else {
                                return Err(self.error(env, node, "G001", "expected RDF subjects"));
                            };
                            if keys.insert(item, vec![vec![]]).is_some() {
                                return Err(self.error(env, node, "G001", "duplicate subject key"));
                            }
                        }
                    }
                    Value::Pattern(p) if p.columns.len() == 1 => {
                        let rows = data.evaluate(&p).map_err(|e| self.fault(env, node, e))?;
                        if rows
                            .rejected
                            .values()
                            .any(crate::algebra::Reason::incomplete)
                        {
                            return Err(self.error(
                                env,
                                node,
                                "T002",
                                "incomplete exclusions cannot establish an eligible subject domain",
                            ));
                        }
                        if !rows.unproven().is_empty() {
                            return Err(self.error(env, node, "T002", "unproven subject contract"));
                        }
                        keys.extend(rows.keys.iter().map(|(k, v)| (k[0].clone(), v.to_vec())));
                    }
                    _ => {
                        return Err(self.error(
                            env,
                            node,
                            "G001",
                            "subjects expects a unary pattern or explicit subject list",
                        ));
                    }
                }
                if keys
                    .keys()
                    .any(|x| !matches!(x, Ground::Iri(_)) && !x.text().starts_with("_:"))
                {
                    return Err(self.error(
                        env,
                        node,
                        "G001",
                        "subject keys must be IRIs or scoped blank nodes",
                    ));
                }
                let replay = match start {
                    Some(start) => self.replayed(env, node, &data, || start)?,
                    None => None,
                };
                Ok(Value::Traversal(Rc::new(Traversal {
                    replay,
                    access: Rc::new(super::Access {
                        closed,
                        ..Default::default()
                    }),
                    view: data,
                    keys,
                    label: self.site(env, node),
                    bounds: Bounds::MANY,
                    obligations: Default::default(),
                    existential: vec![],
                    checks: vec![],
                    fields: Default::default(),
                    projection: None,
                    operation: None,
                    explain: false,
                    shape,
                    lists: None,
                })))
            }
            "edge" => {
                let Value::Iri(p) = self.eval(env, &xs[0])? else {
                    return Err(self.error(env, node, "G002", "edge expects an RDF predicate IRI"));
                };
                let mut axis = |name: &str| {
                    args.named
                        .get(name)
                        .map(|n| self.type_expr(env, n))
                        .transpose()
                };
                let relation = Relation::edge(p, [axis("source")?, axis("target")?]);
                Ok(Value::Relationship(relation.into()))
            }
            "closure" | "transitive" => {
                let v = self.eval(env, &xs[0])?;
                let rel = self.relationship(env, &xs[0], v)?;
                let carrier = if let Some(c) = args.named.get("carrier") {
                    let Value::List(xs) = self.eval(env, c)? else {
                        return Err(self.error(
                            env,
                            c,
                            "G002",
                            "a declared carrier must be a finite list of RDF terms",
                        ));
                    };
                    Some(
                        xs.into_iter()
                            .map(|v| {
                                v.as_ground().ok_or_else(|| {
                                    self.error(env, c, "G002", "expected RDF terms in carrier")
                                })
                            })
                            .collect::<Result<BTreeSet<_>>>()?,
                    )
                } else {
                    None
                };
                rel.reach(name == "closure", carrier)
                    .map(Value::Relationship)
                    .map_err(|e| self.error(env, node, "G002", e))
            }
            "Cardinality" => Err(self.error(
                env,
                node,
                "G003",
                "Cardinality is a field contract inside a shape",
            )),
            _ => self.observe_path(env, node, name, args),
        }
    }
}
