use super::{Args, Atom, Engine, Env, Expr, Op, Value, exact};
use crate::{Ground, algebra::Step, view::View};
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use std::{collections::BTreeMap, rc::Rc};

impl Engine<'_> {
    fn relation(&mut self, env: &Env, view: &View, n: &Node) -> Result<exact::Relation> {
        let mut edges = exact::Relation {
            source: view.identity().into(),
            label: String::new(),
            outgoing: BTreeMap::new(),
        };
        match self.eval(env, n)? {
            Value::Iri(p) => {
                edges.label = p.to_string();
                for (id, f) in view.edges(None, p.as_str(), None) {
                    let [s, _, o] = &f.triple;
                    edges
                        .outgoing
                        .entry(s.clone())
                        .or_default()
                        .insert(o.clone(), vec![view.trace(vec![id])]);
                }
            }
            Value::Pattern(p) if p.columns.len() == 2 => {
                edges.label = p.label.clone();
                let rows = view.evaluate(&p).map_err(|e| self.fault(env, n, e))?;
                if !rows.unproven().is_empty() {
                    return Err(self.error(env, n, "E004", "a recursive edge lacks type evidence"));
                }
                if rows
                    .rejected
                    .values()
                    .any(crate::algebra::Reason::incomplete)
                {
                    return Err(self.error(
                        env,
                        n,
                        "P004",
                        "a recursive edge depends on an incomplete exclusion",
                    ));
                }
                for (k, witnesses) in rows.keys {
                    // Keep an actual witness. This relation is fixed for every
                    // round. Only the set input can depend on the recursion.
                    let mut traces = vec![];
                    for step in &witnesses[0] {
                        match step.as_ref() {
                            Step::Body {
                                derivations,
                                checks,
                                ..
                            } => {
                                traces.extend(derivations.iter().cloned());
                                traces.extend(checks.iter().filter_map(|c| c.evidence.clone()));
                            }
                            _ => {
                                return Err(self.error(
                                    env,
                                    n,
                                    "K003",
                                    "recursive pattern edges require positive body witnesses",
                                ));
                            }
                        }
                    }
                    edges
                        .outgoing
                        .entry(k[0].clone())
                        .or_default()
                        .insert(k[1].clone(), traces);
                }
            }
            _ => {
                return Err(self.error(
                    env,
                    n,
                    "K001",
                    "successors requires an IRI or two-column pattern",
                ));
            }
        }
        Ok(edges)
    }

    pub(super) fn set_operation(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let pos = &args.positional;
        match name {
            "fixpoint" => {
                let limit = self.budget(env, args)?;
                let slot = "$nodes";
                let var = Value::Residual(Expr::variable(slot, self.site(env, node)));
                let v = if pos[0].kind() == Kind::Lambda {
                    let mut frame = env.clone();
                    frame
                        .locals
                        .insert(pos[0].first_token().unwrap().text().into(), var);
                    self.eval(&frame, &pos[0].first_child().unwrap())?
                } else {
                    let step = self.eval(env, &pos[0])?;
                    let unary = Args {
                        positional: vec![pos[0].clone()],
                        named: BTreeMap::new(),
                    };
                    self.invoke(env, node, step, &unary, Some(vec![var]))?
                };
                let body = self.expression_value(env, node, &v)?;
                exact::Fixed::least(body, slot, limit)
                    .map(|f| Value::Fixed(Rc::new(f)))
                    .map_err(|e| self.math_error(env, node, e))
            }
            "successors" | "objects" => {
                let view = self.view_arg(env, &pos[0])?;
                let mut input = self.eval(env, &pos[1])?;
                if name == "objects" {
                    let subject = input
                        .as_ground()
                        .ok_or_else(|| self.error(env, node, "K001", "expected a subject"))?;
                    input = Value::Exact(Atom::Set([subject].into()));
                }
                let edges = self.relation(env, &view, &pos[2])?;
                self.math_op(env, node, Op::Next(Rc::new(edges)), &[input])
            }
            "singleton" => {
                let entry: Ground = self.eval(env, &pos[0])?.as_ground().ok_or_else(|| {
                    self.error(env, node, "K001", "singleton expects a closed RDF term")
                })?;
                Ok(Value::Exact(Atom::Set([entry].into())))
            }
            "count" => {
                let len = match self.eval(env, &pos[0])? {
                    Value::Traversal(path) => return Ok(path.count_value()),
                    Value::Fixed(f) => f.values.len(),
                    Value::Exact(Atom::Set(s)) => s.len(),
                    Value::Graph(g) => g.dataset.triple_count(),
                    Value::Axis(a) => a.keys().len(),
                    Value::Rows(rows) => rows.keys.len(),
                    Value::List(v) => v.len(),
                    // A tensor counts positions along its first axis.
                    Value::Dense(t) => {
                        leading(t.shape()).map_err(|e| self.error(env, node, "B002", e))?
                    }
                    Value::Tracked(v) => {
                        leading(&v.layout().shape).map_err(|e| self.error(env, node, "B002", e))?
                    }
                    _ => {
                        return Err(self.error(
                            env,
                            node,
                            "K001",
                            "expected a set, rows, list or tensor",
                        ));
                    }
                };
                Ok(Value::Integer(len as i64))
            }
            _ => unreachable!(),
        }
    }
}

fn leading(shape: &[usize]) -> std::result::Result<usize, String> {
    shape
        .first()
        .copied()
        .ok_or_else(|| "a scalar has no positions to count".into())
}
