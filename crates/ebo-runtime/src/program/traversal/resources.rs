use super::{Engine, Env, Shape, Value, View};
use crate::{Ground, program::calls::Args, reason::Regime, types::Type, view::Data};
use ebo_core::Iri;
use ebo_modules::{Result, Target};
use ebo_syntax::Node;
use oxrdf::GraphName;
use std::{fmt::Write, rc::Rc};

impl Engine<'_> {
    pub(in crate::program) fn class_shape(
        &mut self,
        env: &Env,
        site: &Node,
        class: &Iri,
    ) -> Result<(View, Rc<Shape>)> {
        let owner = self.module_of(env.instance);
        let instance = match self.program.resolve_expr(owner, site) {
            Ok(Target::Term(id, _)) if self.program.binding(id).owner != owner => {
                self.program.binding(id).owner
            }
            _ => env.instance,
        };
        self.schema_graph(instance)?;
        let mut view = View::new(
            self.resource_data(instance)?,
            Regime::Rdfs,
            GraphName::DefaultGraph,
            Default::default(),
        )
        .map_err(|e| self.fault(env, site, e))?;
        let schema = self
            .schemas
            .iter()
            .find(|s| s.instance == instance)
            .unwrap()
            .clone();
        let shape = schema
            .for_class(&view, class)
            .map_err(|e| self.error(env, site, "G003", e))?
            .ok_or_else(|| {
                self.error(
                    env,
                    site,
                    "G003",
                    format!("no structural contract for {class}"),
                )
            })?;
        view.schema = Some(schema);
        Ok((view, shape))
    }

    pub(in crate::program) fn resource_metadata(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        arg: &Node,
    ) -> Result<Value> {
        let value = self.eval(env, arg)?;
        if let Value::Module(id) = value {
            let source = &self.program.module(self.module_of(id)).source;
            return match name {
                "identity" => oxrdf::NamedNode::new(source.resource_iri.clone())
                    .map(|i| Value::Iri(i.into()))
                    .map_err(|e| self.error(env, node, "G003", e.to_string())),
                "location" => Ok(Value::String(source.location.clone().into())),
                "validators" => self.schema_graph(id),
                _ => Err(self.error(env, node, "G003", "expected a typed resource")),
            };
        }
        if name == "identity" {
            return match value {
                Value::Iri(_) => Ok(value),
                Value::Traversal(t) if t.complete() && t.valid() && t.keys.len() == 1 => {
                    Ok(t.endpoint(t.keys.keys().next().unwrap()))
                }
                _ => Err(self.error(
                    env,
                    node,
                    "G003",
                    "identity requires one established resource",
                )),
            };
        }
        if name == "location" {
            return Err(self.error(env, node, "G003", "location requires a module"));
        }
        let shape = match value {
            Value::Shape(s) if name != "validators" => s,
            Value::Iri(class) => {
                let (v, s) = self.class_shape(env, arg, &class)?;
                if name == "validators" {
                    return Ok(Value::Graph(v.schema.unwrap().graph.clone()));
                }
                s
            }
            Value::Traversal(t) => {
                if name == "validators"
                    && let Some(schema) = &t.view.schema
                {
                    return Ok(Value::Graph(schema.graph.clone()));
                }
                t.shape
                    .clone()
                    .ok_or_else(|| self.error(env, node, "G003", "select a typed view"))?
            }
            _ => {
                return Err(self.error(env, node, "G003", "expected a class, shape or typed path"));
            }
        };
        let Type::Record(types) = shape.record_type(self, env, node)? else {
            unreachable!()
        };
        let mut fields = vec![];
        let mut display = shape.fields().collect::<Vec<_>>();
        if matches!(name, "editor" | "describe") {
            display.sort_by_key(|(k, _, _)| shape.presentation(k).0.unwrap_or(i64::MAX))
        }
        for (label, p, bounds) in display {
            let f = types.iter().find(|f| &f.predicate == p).unwrap();
            if name == "numericFields"
                && !matches!(
                    f.expected,
                    Type::Primitive("Int" | "Float32" | "Float64" | "Rational")
                )
            {
                continue;
            }
            fields.push(if matches!(name, "properties" | "numericFields") {
                Value::Iri(p.clone())
            } else {
                Value::Record(
                    [
                        ("name".into(), Value::String(label.into())),
                        (
                            "label".into(),
                            Value::String(shape.presentation(label).1.into()),
                        ),
                        ("predicate".into(), Value::Iri(p.clone())),
                        ("type".into(), Value::String(f.expected.to_string().into())),
                        ("required".into(), Value::Bool(bounds.min > 0)),
                        ("many".into(), Value::Bool(bounds.max.is_none())),
                    ]
                    .into(),
                )
            });
        }
        Ok(Value::List(fields.into()))
    }

    pub(in crate::program) fn propose(
        &mut self,
        env: &Env,
        node: &Node,
        head: &Node,
        class: Iri,
        args: &Args,
    ) -> Result<Value> {
        let fail = |e: &Self, s: &str| e.error(env, node, "G003", s);
        if !args.positional.is_empty() {
            return Err(fail(self, "a proposal needs named fields"));
        }
        let id = args
            .named
            .get("id")
            .ok_or_else(|| fail(self, "supply an explicit id"))?;
        let Value::Iri(id) = self.eval(env, id)? else {
            return Err(fail(self, "id must be an IRI"));
        };
        let (view, shape) = if let Some(n) = args.named.get("data") {
            let v = self.view_arg(env, n)?;
            if !v.paths_closed || v.name != GraphName::DefaultGraph {
                return Err(fail(self, "proposal requires a complete default graph"));
            }
            let s = v
                .schema
                .as_ref()
                .ok_or_else(|| fail(self, "select shapes on the snapshot"))?
                .for_class(&v, &class)
                .map_err(|e| fail(self, &e))?
                .ok_or_else(|| fail(self, "missing shape"))?;
            (v, s)
        } else {
            {
                let (v, s) = self.class_shape(env, head, &class)?;
                (Rc::new(v), s)
            }
        };
        let focus = Ground::Iri(id.clone());
        if view.facts().any(|f| *f.triple[0] == focus) {
            return Err(fail(self, "id already has assertions"));
        }
        let mut ttl = format!("{id} a {class} .\n");
        for (name, arg) in &args.named {
            if name == "id" || name == "data" {
                continue;
            }
            let (_, p, _) = shape
                .fields()
                .find(|(key, _, _)| key == name)
                .ok_or_else(|| self.error(env, arg, "G003", format!("unexpected field {name}")))?;
            let values = match self.eval(env, arg)? {
                Value::List(items) => items,
                item => vec![item].into(),
            };
            for item in values {
                let value = item
                    .as_ground()
                    .ok_or_else(|| fail(self, "expected a ground RDF value"))?;
                match value {
                    Ground::Iri(i) => writeln!(ttl, "{id} {p} {i} .").unwrap(),
                    Ground::Other(s) if s.starts_with('"') => {
                        writeln!(ttl, "{id} {p} {s} .").unwrap()
                    }
                    _ => return Err(fail(self, "expected a literal or IRI")),
                }
            }
        }
        let delta = Data::load("proposal.ttl", ttl.as_bytes()).map_err(|e| fail(self, &e))?;
        let proposed = view
            .revise(Rc::new(view.data.merge_dataset(&delta)))
            .map_err(|e| self.fault(env, node, e))?;
        let schema = View::new(
            view.schema.as_ref().unwrap().graph.clone(),
            Regime::None,
            GraphName::DefaultGraph,
            Default::default(),
        )
        .map_err(|e| self.fault(env, node, e))?;
        let report =
            crate::validation::validate_selected(&proposed, &schema, Some(&[focus.clone()].into()))
                .map_err(|e| self.fault(env, node, e))?;
        if !report.targets.iter().any(|t| t.focus == focus) {
            return Err(fail(self, "uncovered proposal"));
        }
        if let Some(v) = report.results.iter().find(|v| v.focus == focus) {
            return Err(fail(self, &v.message));
        }
        Ok(self.own_graph(env, delta))
    }
}
