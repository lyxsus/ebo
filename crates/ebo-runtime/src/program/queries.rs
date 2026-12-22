use super::{Engine, Env, Value, calls::Args};
use crate::reason::Regime;
use crate::{
    algebra::Operator,
    view::{Data, View},
};
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use oxrdf::GraphName;
use std::{collections::BTreeSet, rc::Rc};

impl Engine<'_> {
    pub(super) fn query(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let pos = &args.positional;
        match name {
            "equivalent"
                if pos[2].kind() == Kind::Reference
                    && pos[2].first_token().unwrap().text() == "integerLogic" =>
            {
                let (Value::Description(a), Value::Description(b)) =
                    (self.eval(env, &pos[0])?, self.eval(env, &pos[1])?)
                else {
                    return Err(self.error(
                        env,
                        node,
                        "X001",
                        "integerLogic expects two inert descriptions",
                    ));
                };
                Ok(Value::Bool(a.alpha_equivalent(&b)))
            }
            "validate" | "conforms" | "equivalent" => {
                if name == "equivalent"
                    && (pos[2].kind() != Kind::Reference
                        || pos[2].first_token().unwrap().text() != "simpleEntailment")
                {
                    return Err(self.error(
                        env,
                        &pos[2],
                        "I003",
                        "equivalence requires simpleEntailment or integerLogic",
                    ));
                }
                let mut focus = None;
                let (a, b) = if pos.len() == 1 {
                    let Value::Traversal(t) = self.eval(env, &pos[0])? else {
                        return Err(self.error(env, node, "T001", "expected a graph-bound view"));
                    };
                    if !t.can_validate() {
                        return Err(self.error(
                            env,
                            node,
                            "G003",
                            "validation needs a nonempty complete focus with class coverage and unrestricted access",
                        ));
                    }
                    let schema = t
                        .view
                        .schema
                        .as_ref()
                        .ok_or_else(|| self.error(env, node, "G003", "no schema selected"))?;
                    let b = View::new(
                        schema.graph.clone(),
                        Regime::None,
                        GraphName::DefaultGraph,
                        BTreeSet::new(),
                    )
                    .map_err(|e| self.fault(env, node, e))?;
                    focus = Some(t.clone());
                    (t.view.clone(), Rc::new(b))
                } else {
                    (self.view_arg(env, &pos[0])?, self.view_arg(env, &pos[1])?)
                };

                if name == "equivalent" {
                    return crate::entailment::equivalent(&a, &b)
                        .map(Value::Bool)
                        .map_err(|f| self.fault(env, node, f));
                }
                let mut report = crate::validation::validate_selected(
                    &a,
                    &b,
                    focus
                        .as_ref()
                        .map(|t| t.keys.keys().cloned().collect::<BTreeSet<_>>())
                        .as_ref(),
                )
                .map_err(|f| self.fault(env, node, f))?;
                if let Some(t) = focus {
                    report
                        .targets
                        .retain(|item| t.keys.contains_key(&item.focus));
                    report
                        .results
                        .retain(|item| t.keys.contains_key(&item.focus));
                    if t.keys
                        .keys()
                        .any(|key| !report.targets.iter().any(|target| &target.focus == key))
                    {
                        return Err(self.error(
                            env,
                            node,
                            "G003",
                            "selected shapes did not cover every requested focus",
                        ));
                    }
                }
                if name == "validate" {
                    if let Some(first) = report.results.first() {
                        let summary = match report.results.len() {
                            1 => "1 violation".to_owned(),
                            n => format!("{n} violations. First finding"),
                        };
                        let mut problem = self.error(
                            env,
                            node,
                            "V004",
                            format!("{summary} · {} · {}", first.focus.text(), first.message),
                        );
                        problem.notes.push(format!(
                            "{} from {}{}. Omit --checked to inspect all findings.",
                            first.component,
                            first.shape.text(),
                            first
                                .path_text
                                .as_ref()
                                .map_or(String::new(), |p| format!(" on {p}"))
                        ));
                        self.unmet(problem)?;
                    }
                    Ok(Value::Validation(Rc::new(report)))
                } else {
                    Ok(Value::Bool(report.conforms()))
                }
            }
            "asserted" | "canonicalize" => {
                let Value::Snapshot(view) = self.eval(env, &pos[0])? else {
                    return Err(self.error(
                        env,
                        node,
                        "P001",
                        format!("{name} expects a snapshot"),
                    ));
                };
                if name == "asserted" {
                    return Ok(Value::Graph(Rc::new(view.asserted())));
                }
                view.canonicalize()
                    .map(|v| Value::Snapshot(Rc::new(v)))
                    .map_err(|f| self.fault(env, node, f))
            }
            "reportGraph" => {
                let Value::Validation(r) = self.eval(env, &pos[0])? else {
                    return Err(self.error(
                        env,
                        node,
                        "P001",
                        "reportGraph requires a validation report",
                    ));
                };
                let dataset = r.as_dataset().map_err(|f| self.fault(env, node, f))?;
                Ok(self.own_graph(
                    env,
                    Data::new(
                        format!("validation of {} against {}", r.view, r.shapes),
                        dataset,
                    ),
                ))
            }
            "load" => {
                if self.suspended > 0 {
                    return Err(self.error(
                        env,
                        node,
                        "K003",
                        "select a branch before acquiring graph inputs",
                    ));
                }
                let Value::String(path) = self.eval(env, &pos[0])? else {
                    return Err(self.error(env, node, "R003", "load requires a local path"));
                };
                let owner = &self
                    .program
                    .module(self.module_of(env.instance))
                    .source
                    .location;
                let source =
                    (self.read)(owner, &path).map_err(|s| self.error(env, node, "R003", s))?;

                let module = self.module_of(env.instance);
                if let Some(log) = &mut self.observations {
                    log.record(module, path, source.text.as_bytes())
                        .map_err(|s| self.error(env, node, "S002", s))?;
                }
                let data = Data::load_at(
                    &source.location,
                    &source.resource_iri,
                    source.text.as_bytes(),
                )
                .map_err(|s| self.error(env, node, "R003", format!("{} ({s})", source.location)))?;
                let pinned = self
                    .graph_inputs
                    .entry(source.location)
                    .or_insert_with(|| data.source.clone());
                if pinned != &data.source {
                    return Err(self.error(
                        env,
                        node,
                        "R003",
                        "graph content changed during evaluation",
                    ));
                }
                Ok(self.own_graph(env, data))
            }
            "snapshot" | "materialize" => self.snapshot(env, node, args),
            "remove" | "add" => {
                let (Value::Snapshot(view), Value::Graph(delta)) =
                    (self.eval(env, &pos[0])?, self.eval(env, &pos[1])?)
                else {
                    return Err(self.error(
                        env,
                        node,
                        "P001",
                        format!("{name} requires a snapshot and graph"),
                    ));
                };
                let data = if name == "add" {
                    view.data.add(&view.name, &delta)
                } else {
                    view.data.remove(&view.name, &delta)
                }
                .map_err(|e| self.error(env, node, "P001", e))?;
                view.revise(Rc::new(data))
                    .map(|v| Value::Snapshot(Rc::new(v)))
                    .map_err(|e| self.fault(env, node, e))
            }
            "checkTypes" if pos.len() == 3 => {
                let view = self.view_arg(env, &pos[0])?;
                let value = self.eval(env, &pos[1])?;
                let ty = self.type_expr(env, &pos[2])?;
                let check = ty
                    .check(
                        Some(&view),
                        value.as_ground().as_ref(),
                        value.kind(),
                        "value",
                        self.site(env, &pos[2]),
                    )
                    .map_err(|f| self.fault(env, node, f))?;
                if check.status != crate::types::Status::Established {
                    self.unmet(self.error(env, &pos[2], "E004", check.reason.clone()))?;
                }
                Ok(Value::Check(Rc::new(check)))
            }
            "watch" => {
                let (Value::Snapshot(view), Value::Pattern(plan)) =
                    (self.eval(env, &pos[0])?, self.eval(env, &pos[1])?)
                else {
                    return Err(self.error(
                        env,
                        node,
                        "J001",
                        "watch expects a snapshot and a pattern",
                    ));
                };
                let by = match args.named.get("by") {
                    None => vec![],
                    Some(by) if by.kind() == Kind::List => by
                        .children()
                        .map(|c| self.column(env, &c))
                        .collect::<Result<_>>()?,
                    Some(by) => vec![self.column(env, by)?],
                };
                let w = crate::incremental::Watch::new(view, plan, &by)
                    .map_err(|e| self.fault(env, node, e))?;
                self.watch_value(env, node, w)
            }
            "advance" => {
                let (Value::Watch(w), Value::Snapshot(view)) =
                    (self.eval(env, &pos[0])?, self.eval(env, &pos[1])?)
                else {
                    return Err(self.error(
                        env,
                        node,
                        "J001",
                        "advance expects a watch and a snapshot",
                    ));
                };
                let w = w.advance(view).map_err(|e| self.fault(env, node, e))?;
                self.watch_value(env, node, w)
            }
            "current" | "verifyWatch" => {
                let Value::Watch(w) = self.eval(env, &pos[0])? else {
                    return Err(self.error(env, node, "J001", "expected a watch"));
                };
                if name == "current" {
                    let rows = w.current();
                    self.check_output(env, node, &rows)?;
                    Ok(Value::Rows(rows))
                } else {
                    w.verify().map_err(|e| self.fault(env, node, e))?;
                    Ok(Value::Bool(true))
                }
            }
            "match" | "checkTypes" => {
                let view = self.view_arg(env, &pos[0])?;
                let input = self.eval(env, &pos[1])?;
                if let Value::Relationship(rel) = &input {
                    let rows = rel
                        .evaluate(&view, None)
                        .map_err(|e| self.error(env, node, "G002", e))?;
                    self.check_output(env, node, &rows)?;
                    return Ok(Value::Rows(Rc::new(rows)));
                }
                let Value::Pattern(pattern) = input else {
                    return Err(self.error(
                        env,
                        node,
                        "P001",
                        format!("{name} requires a snapshot and pattern"),
                    ));
                };
                let rows = view
                    .evaluate(&pattern)
                    .map_err(|f| self.fault(env, node, f))?;
                self.check_output(env, node, &rows)?;
                Ok(Value::Rows(Rc::new(rows)))
            }
            "project" => {
                let cols = pos[1..]
                    .iter()
                    .map(|n| self.column(env, n))
                    .collect::<Result<Vec<_>>>()?;
                match self.eval(env, &pos[0])? {
                    Value::Pattern(p) => p.project(cols).map(Value::Pattern),
                    Value::Rows(rows) => rows.project(&cols).map(|v| Value::Rows(Rc::new(v))),
                    _ => Err("project requires a pattern or rows".into()),
                }
                .map_err(|s| self.error(env, node, "P001", s))
            }
            "atLeast" => self.threshold(env, node, args),
            "why" | "whyNot" => self.explain(env, node, args, name == "whyNot"),
            "map" => {
                let f = self.eval(env, &pos[0])?;
                match self.eval(env, &pos[1])? {
                    Value::Traversal(path) => self.map_subjects(env, node, &f, &path),
                    Value::List(values) => self.mapped(env, node, &f, values).map(Value::List),
                    Value::Mapped(axis, values) => self
                        .mapped(env, node, &f, (*values).clone())
                        .map(|v| Value::Mapped(axis, v.into())),
                    _ => Err(self.error(
                        env,
                        node,
                        "P001",
                        "map requires a list or graph-bound subjects",
                    )),
                }
            }
            "intersectAll" => {
                let Value::List(values) = self.eval(env, &pos[0])? else {
                    return Err(self.error(env, node, "P001", "expected a list of rows"));
                };
                let mut it = values.into_iter();
                let Some(Value::Rows(mut acc)) = it.next() else {
                    return Err(self.error(env, node, "P001", "expected a nonempty list of rows"));
                };
                for v in it {
                    let Value::Rows(rows) = v else {
                        return Err(self.error(env, node, "P001", "expected rows"));
                    };
                    if acc.columns.len() != rows.columns.len()
                        || !acc.columns.iter().all(|c| rows.columns.contains(c))
                    {
                        return Err(self.error(
                            env,
                            node,
                            "P001",
                            "intersection requires matching schemas",
                        ));
                    }
                    acc = Rc::new(
                        acc.combine(Operator::Join, &rows)
                            .map_err(|s| self.error(env, node, "P001", s))?,
                    );
                }
                Ok(Value::Rows(acc))
            }
            _ => Err(self.error(
                env,
                node,
                "R001",
                format!("unknown function or unsupported call {name}"),
            )),
        }
    }

    pub(super) fn view_arg(&mut self, env: &Env, node: &Node) -> Result<Rc<View>> {
        match self.eval(env, node)? {
            Value::Snapshot(v) => Ok(v),
            Value::Module(id) => View::new(
                self.resource_data(id)?,
                Regime::None,
                GraphName::DefaultGraph,
                BTreeSet::new(),
            )
            .map(Rc::new)
            .map_err(|f| self.fault(env, node, f)),
            Value::Graph(d) => View::new(d, Regime::None, GraphName::DefaultGraph, BTreeSet::new())
                .map(Rc::new)
                .map_err(|f| self.fault(env, node, f)),
            other => Err(self.error(
                env,
                node,
                "P001",
                format!("expected a graph or snapshot, got {}", other.kind()),
            )),
        }
    }

    fn snapshot(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        let profile = match args.positional.get(1).or_else(|| args.named.get("infer")) {
            None => Regime::None,
            Some(n) => match (n.kind(), n.first_token().unwrap().text()) {
                (Kind::Reference, "none") => Regime::None,
                (Kind::Reference, "subclass") => Regime::Subclass,
                (Kind::Reference, "rdfs" | "rdfsClosure") => Regime::Rdfs,
                (Kind::Reference, "owlRL") => Regime::OwlRl,
                _ => {
                    return Err(self.error(
                        env,
                        n,
                        "P001",
                        "infer expects none, subclass, rdfsClosure or owlRL",
                    ));
                }
            },
        };
        let mut graph = GraphName::DefaultGraph;
        if let Some(n) = args.named.get("named") {
            let Value::Iri(i) = self.eval(env, n)? else {
                return Err(self.error(env, n, "P001", "expected a named graph IRI"));
            };
            graph = GraphName::NamedNode(i.as_ref().clone());
        }
        let mut complete = BTreeSet::new();
        let mut closed = false;
        let mut scoped = BTreeSet::new();
        if let Some(n) = args.named.get("complete") {
            let values = match self.eval(env, n)? {
                Value::Bool(b) => {
                    closed = b;
                    vec![]
                }
                Value::List(values) => values,
                _ => {
                    return Err(self.error(
                        env,
                        n,
                        "P001",
                        "complete expects a Boolean or a list of predicates",
                    ));
                }
            };
            for v in values {
                match v {
                    Value::Iri(i) => {
                        complete.insert(i);
                    }
                    Value::Record(mut fields) if fields.len() == 2 => {
                        let (Some(Value::Iri(s)), Some(Value::Iri(p))) =
                            (fields.remove("subject"), fields.remove("predicate"))
                        else {
                            return Err(self.error(
                                env,
                                n,
                                "P001",
                                "coverage requires exactly (subject: IRI, predicate: IRI)",
                            ));
                        };
                        scoped.insert((s, p));
                    }
                    _ => {
                        return Err(self.error(
                            env,
                            n,
                            "P001",
                            "expected a predicate IRI or (subject: IRI, predicate: IRI)",
                        ));
                    }
                }
            }
        }
        let data = self.data_arg(env, &args.positional[0])?;
        let incremental = match args.named.get("incremental") {
            None => false,
            Some(n) => match self.eval(env, n)? {
                Value::Bool(b) => b,
                _ => return Err(self.error(env, n, "P001", "incremental expects a Boolean")),
            },
        };
        let schema = if let Some(arg) = args.named.get("shapes") {
            let graph = self.data_arg(env, arg)?;
            Some(
                if let Some(s) = self.schemas.iter().find(|s| Rc::ptr_eq(&s.graph, &graph)) {
                    s.clone()
                } else {
                    self.external_schema(env, arg, graph)?
                },
            )
        } else {
            None
        };
        if incremental {
            View::tracked(data, profile, graph, complete)
        } else {
            View::new(data, profile, graph, complete)
        }
        .map(|mut v| {
            v.schema = schema;
            v.paths_closed = closed;
            v.scoped = scoped;
            Value::Snapshot(Rc::new(v))
        })
        .map_err(|e| self.fault(env, node, e))
    }

    fn column(&self, env: &Env, n: &Node) -> Result<String> {
        let t = n.first_token().unwrap();
        if n.kind() == Kind::Reference && t.kind() == Kind::Var {
            Ok(t.text().into())
        } else {
            Err(self.error(env, n, "P001", "expected a logical variable such as ?r"))
        }
    }

    fn threshold(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        let (Some(by), Some(distinct)) = (args.named.get("by"), args.named.get("distinct")) else {
            return Err(self.error(env, node, "P001", "atLeast needs both by and distinct"));
        };
        let columns = if by.kind() == Kind::List {
            by.children()
                .map(|c| self.column(env, &c))
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![self.column(env, by)?]
        };
        let distinct = self.column(env, distinct)?;
        let Value::Integer(n) = self.eval(env, &args.positional[1])? else {
            return Err(self.error(env, node, "P001", "threshold must be a positive integer"));
        };
        let n = usize::try_from(n)
            .map_err(|_| self.error(env, node, "P001", "threshold is out of range"))?;
        let Value::Pattern(plan) = self.eval(env, &args.positional[0])? else {
            return Err(self.error(env, node, "P001", "atLeast expects a pattern"));
        };
        plan.at_least(n, columns, &distinct)
            .map(Value::Pattern)
            .map_err(|s| self.error(env, node, "P001", s))
    }

    fn watch_value(
        &mut self,
        env: &Env,
        node: &Node,
        watch: crate::incremental::Watch,
    ) -> Result<Value> {
        if watch.unproven() {
            self.unmet(self.error(env, node, "E004", "unmet signature obligations in watch"))?;
        }
        Ok(Value::Watch(Rc::new(watch)))
    }

    fn check_output(&mut self, env: &Env, node: &Node, rows: &crate::algebra::Rows) -> Result<()> {
        if self.evidence.failure.is_none() {
            let unproven = rows.unproven();
            if let Some(first) = unproven.first() {
                let mut err = self.error(
                    env,
                    node,
                    "E004",
                    format!(
                        "{} unmet output promise{}. {} · {}",
                        unproven.len(),
                        if unproven.len() == 1 { "" } else { "s" },
                        first.variable,
                        first.reason
                    ),
                );
                err.notes.push(format!(
                    "annotation at {}. Omit --checked to inspect candidates.",
                    first.site
                ));
                self.unmet(err)?;
            }
            if rows
                .rejected
                .values()
                .any(crate::algebra::Reason::incomplete)
            {
                self.unmet(self.error(
                    env,
                    node,
                    "P004",
                    "incomplete anti-join input. Inspect the unresolved keys",
                ))?;
            }
        }
        Ok(())
    }

    fn explain(&mut self, env: &Env, node: &Node, args: &Args, negative: bool) -> Result<Value> {
        let (subject, reductions) = self.explained(env, &args.positional[0])?;
        if let Value::Traversal(mut path) = subject {
            if !args.named.is_empty() {
                return Err(self.error(env, node, "G001", "why(path) takes no key arguments"));
            }
            Rc::make_mut(&mut path).explain = true;
            return Ok(Value::Traversal(path));
        }
        let columns = match &subject {
            Value::Watch(w) => w.columns(),
            Value::Rows(rows) => &rows.columns,
            Value::Cards(c) => &c.rows().columns,
            _ if !negative && args.named.is_empty() => {
                return Ok(Value::Calculation {
                    subject: Rc::new(subject),
                    reductions,
                });
            }
            _ => return Err(self.error(env, node, "P001", "expected rows, a watch or cards")),
        };
        let labels: Vec<_> = columns.iter().map(|s| s.trim_start_matches('?')).collect();
        self.signature(env, node, args, 1, &labels)?;
        let mut key = Vec::new();
        for label in labels {
            let arg = args
                .named
                .get(label)
                .ok_or_else(|| self.error(env, node, "P001", format!("missing key {label}")))?;
            let term = self
                .eval(env, arg)?
                .as_ground()
                .ok_or_else(|| self.error(env, arg, "P001", "expected an RDF term as key"))?;
            key.push(term);
        }
        let from_watch = matches!(subject, Value::Watch(_));
        let rows = match subject {
            Value::Watch(w) => w.for_explanation(&key),
            Value::Rows(rows) => rows,
            Value::Cards(c) => c.rows(),
            _ => unreachable!("checked subject"),
        };
        if from_watch
            && rows
                .reason(&key)
                .is_some_and(crate::algebra::Reason::incomplete)
        {
            self.unmet(self.error(env, node, "P004", "missing completeness for this key"))?;
        }
        Ok(Value::Explanation {
            negative,
            rows,
            key,
        })
    }
}
