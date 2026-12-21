use super::{Engine, Env, Value, calls::Args};
use crate::logic::{Clause, DEFAULT_BUDGET, Derivation, Part, Policy, Result, Template};

use rdfx_syntax::Node;
use std::rc::Rc;

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "rule" | "evidenceFor" => (2, &[]),
        "parseSource" | "syntaxRoot" | "theory" | "reflect" | "conclusions" => (1, &[]),
        "derive" => (2, &["budget"]),
        "verifyEvidence" => (4, &[]),
        _ => return None,
    })
}
fn part(v: &Value) -> Result<Part> {
    match v {
        Value::Iri(n) => Ok(Part::Name(n.clone())),
        Value::Residual(e) => e
            .var()
            .map(|v| Part::Var(v.to_owned()))
            .ok_or_else(|| "expected a bare logical variable".into()),
        _ => Err("expected an IRI or a bare logical variable".into()),
    }
}
fn template(v: &Value) -> Result<Template> {
    let Value::List(items) = v else {
        return Err("expected a triple template".into());
    };
    let [s, p, o] = items.as_slice() else {
        return Err("expected [subject, predicate, object]".into());
    };
    Ok([part(s)?, part(p)?, part(o)?])
}

fn row(triple: &Value) -> Result<crate::logic::Row> {
    let [Part::Name(s), Part::Name(p), Part::Name(o)] = template(triple)? else {
        return Err("evidence requires a ground IRI triple".into());
    };
    Ok([s, p, o])
}

fn apply(name: &str, pos: &[Value], budget: usize) -> Result<Value> {
    Ok(match (name, pos) {
        ("rule", [Value::List(body), head]) => Value::Clause(Rc::new(Clause::new(
            body.iter().map(template).collect::<Result<_>>()?,
            template(head)?,
        )?)),
        ("rule", [Value::Pattern(body), head]) => {
            Value::Clause(Rc::new(Clause::from_pattern(body, template(head)?)?))
        }
        ("theory", [Value::List(items)]) => {
            let rules = items
                .iter()
                .map(|v| match v {
                    Value::Clause(c) => Ok((**c).clone()),
                    _ => Err("theory requires a list of rules".to_string()),
                })
                .collect::<Result<_>>()?;
            Value::Theory(Rc::new(Policy::new(rules)?))
        }
        ("derive", [Value::Snapshot(s), Value::Theory(t)]) => {
            Value::Derivation(Rc::new(Derivation::run(s.clone(), t.clone(), budget)?))
        }
        ("conclusions", [Value::Derivation(run)]) => Value::Graph(Rc::new(run.graph())),
        ("evidenceFor", [Value::Derivation(run), triple]) => {
            Value::Evidence(Rc::new(run.evidence(row(triple)?)))
        }
        (
            "verifyEvidence",
            [
                Value::Snapshot(s),
                Value::Theory(t),
                expected,
                Value::Evidence(e),
            ],
        ) => Value::Bool(e.verify(s, t, &row(expected)?)),
        ("parseSource", [Value::String(src)]) => {
            Value::Syntax(Rc::new(crate::syntax_graph::Syntax::parse(src)?))
        }
        ("syntaxRoot", [Value::Syntax(tree)]) => Value::Iri(tree.nodes()[tree.root()].id.clone()),
        ("reflect", [Value::Syntax(tree)]) => Value::Graph(Rc::new(tree.reflect())),
        ("reflect", [Value::Clause(c)]) => Value::Graph(Rc::new(c.reflect())),
        ("reflect", [Value::Theory(t)]) => Value::Graph(Rc::new(t.reflect())),
        ("reflect", [Value::Evidence(e)]) => Value::Graph(Rc::new(e.reflect())),
        _ => return Err(format!("unsupported arguments to {name}")),
    })
}

impl Engine<'_> {
    pub(super) fn logic(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> rdfx_modules::Result<Value> {
        let values = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<rdfx_modules::Result<Vec<_>>>()?;
        let budget = if let Some(n) = args.named.get("budget") {
            match self.eval(env, n)? {
                Value::Integer(v) if v >= 0 => v as usize,
                _ => {
                    return Err(self.error(env, n, "K001", "budget must be a nonnegative integer"));
                }
            }
        } else {
            DEFAULT_BUDGET
        };
        let value = apply(name, &values, budget).map_err(|e| self.error(env, node, "K001", e))?;
        Ok(match value {
            Value::Graph(data) => self.own_graph(env, Rc::unwrap_or_clone(data)),
            other => other,
        })
    }
}
