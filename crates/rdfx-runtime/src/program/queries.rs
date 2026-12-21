use super::{Engine, Env, Value, calls::Args};
use crate::{
    algebra::Operator,
    view::{Data, View},
};
use oxrdf::GraphName;
use rdfx_core::Profile;
use rdfx_modules::Result;
use rdfx_syntax::{Kind, Node};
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
        let err = |text: &str| {
            self.program
                .error(self.module_of(env.instance), node, "P001", text)
        };
        match name {
            "load" => {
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

                let data = Data::load(&source.location, source.text.as_bytes()).map_err(|s| {
                    self.error(env, node, "R003", format!("{} ({s})", source.location))
                })?;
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
            "snapshot" => self.snapshot(env, node, args),
            "remove" => {
                let (Value::Snapshot(view), Value::Graph(delta)) =
                    (self.eval(env, &pos[0])?, self.eval(env, &pos[1])?)
                else {
                    return Err(self.error(
                        env,
                        node,
                        "P001",
                        "remove requires a snapshot and graph",
                    ));
                };
                let data = view
                    .data
                    .difference(&delta)
                    .map_err(|e| self.error(env, node, "P001", e))?;
                View::new(
                    Rc::new(data),
                    view.profile,
                    view.name.clone(),
                    view.complete.clone(),
                )
                .map(|v| Value::Snapshot(Rc::new(v)))
                .map_err(|e| self.error(env, node, "P001", e))
            }
            "match" | "checkTypes" => {
                let (Value::Snapshot(view), Value::Pattern(pattern)) =
                    (self.eval(env, &pos[0])?, self.eval(env, &pos[1])?)
                else {
                    return Err(self.error(
                        env,
                        node,
                        "P001",
                        format!("{name} requires a snapshot and pattern"),
                    ));
                };
                view.evaluate(&pattern)
                    .map(|rows| Value::Rows(Rc::new(rows)))
                    .map_err(|e| self.error(env, node, "P001", e))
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
                if pos[0].kind() != Kind::Lambda {
                    return Err(err("map requires a single-parameter lambda"));
                }
                let Value::List(values) = self.eval(env, &pos[1])? else {
                    return Err(self.error(env, node, "P001", "map requires a list"));
                };
                let mut frame = env.clone();
                let param = pos[0].first_token().unwrap();
                let body = pos[0].first_child().unwrap();
                values
                    .into_iter()
                    .map(|v| {
                        frame.locals.insert(param.text().into(), v);
                        self.eval(&frame, &body)
                    })
                    .collect::<Result<_>>()
                    .map(Value::List)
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

    fn snapshot(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        let profile = match args.named.get("infer") {
            None => Profile::None,
            Some(n) if n.kind() == Kind::Reference && n.first_token().unwrap().text() == "none" => {
                Profile::None
            }
            Some(n)
                if n.kind() == Kind::Reference && n.first_token().unwrap().text() == "subclass" =>
            {
                Profile::Subclass
            }
            Some(n) => return Err(self.error(env, n, "P001", "infer expects none or subclass")),
        };
        let mut graph = GraphName::DefaultGraph;
        if let Some(n) = args.named.get("named") {
            let Value::Iri(i) = self.eval(env, n)? else {
                return Err(self.error(env, n, "P001", "expected a named graph IRI"));
            };
            graph = GraphName::NamedNode(i.as_ref().clone());
        }
        let mut complete = BTreeSet::new();
        if let Some(n) = args.named.get("complete") {
            let Value::List(values) = self.eval(env, n)? else {
                return Err(self.error(env, n, "P001", "complete expects a list of predicates"));
            };
            for v in values {
                let Value::Iri(i) = v else {
                    return Err(self.error(env, n, "P001", "expected a predicate IRI"));
                };
                complete.insert(i);
            }
        }
        let Value::Graph(data) = self.eval(env, &args.positional[0])? else {
            return Err(self.error(env, node, "P001", "snapshot requires a graph"));
        };
        View::new(data, profile, graph, complete)
            .map(|v| Value::Snapshot(Rc::new(v)))
            .map_err(|e| self.error(env, node, "P001", e))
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

    fn explain(&mut self, env: &Env, node: &Node, args: &Args, negative: bool) -> Result<Value> {
        let Value::Rows(rows) = self.eval(env, &args.positional[0])? else {
            return Err(self.error(env, node, "P001", "expected a result from match"));
        };
        let labels: Vec<_> = rows
            .columns
            .iter()
            .map(|s| s.trim_start_matches('?'))
            .collect();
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
        Ok(Value::Explanation {
            negative,
            rows,
            key,
        })
    }
}
