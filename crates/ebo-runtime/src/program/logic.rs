use super::{Engine, Env, Instance, Value, calls::Args};
use crate::logic::{Clause, DEFAULT_BUDGET, Derivation, Part, Policy, Result, Template};

use crate::logic::{RuleDiscovery, RulePlan, RuleProof};
use crate::view::Data;
use ebo_data::Dataset;
use ebo_modules::{KindOfBinding, library, standard::Native};
use ebo_syntax::Node;
use std::{collections::BTreeSet, rc::Rc};

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "rule" | "evidenceFor" | "assembleCode" | "verifyCode" => (2, &[]),
        "executeCode" | "parseProgram" | "invokeScoped" => (1, &[]),
        "reviseProgram" => (2, &[]),
        "invokeGraph" | "resourceRead" => (4, &[]),
        "executionContext" | "inspectContext" => (1, &[]),
        "branch" | "resourcePage" => (2, &[]),
        "evaluate" => (2, &["input"]),
        "emitValue" => (1, &["state", "info"]),
        "parseExpression" | "syntaxText" | "parseSource" | "syntaxRoot" | "theory"
        | "conclusions" => (1, &[]),
        "reflect" => (1, &["code", "semantic"]),
        "derive" | "proveRule" => (2, &["budget"]),
        "discoverRules" => (4, &["budget"]),
        "extend" => (2, &[]),
        "verifyRule" => (3, &[]),
        "ruleResults" | "claimOf" => (1, &[]),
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
        ("proveRule", [Value::Theory(policy), Value::Clause(c)]) => Value::RuleProof(Rc::new(
            RuleProof::prove(policy.clone(), (**c).clone(), budget)?,
        )),
        ("verifyRule", [Value::Theory(policy), Value::Clause(c), Value::RuleProof(p)]) => {
            Value::Bool(p.verify(policy, c))
        }
        (
            "discoverRules",
            [
                Value::Theory(t),
                Value::Snapshot(s),
                Value::Iri(label),
                Value::List(templates),
            ],
        ) => {
            let clauses = templates
                .iter()
                .map(|v| match v {
                    Value::Clause(c) => Ok((**c).clone()),
                    _ => Err("expected a list of rule templates".to_string()),
                })
                .collect::<Result<Vec<_>>>()?;
            Value::RuleDiscovery(Rc::new(RuleDiscovery::discover(
                t.clone(),
                s,
                label,
                &clauses,
                budget,
            )?))
        }
        ("ruleResults", [Value::RuleDiscovery(r)]) => {
            Value::List(r.results().iter().cloned().map(Value::RuleProof).collect())
        }
        ("claimOf", [Value::RuleProof(p)]) => Value::Clause(Rc::new(p.claim().clone())),
        ("reflect", [Value::RuleProof(p)]) => Value::Graph(Rc::new(p.reflect())),
        ("extend", [Value::Theory(t), Value::RuleProof(p)]) => {
            Value::RulePlan(Rc::new(RulePlan::one(t.clone(), p.clone())?))
        }
        ("extend", [Value::Theory(t), Value::RuleDiscovery(d)]) => {
            Value::RulePlan(Rc::new(RulePlan::from_search(t.clone(), d)?))
        }
        ("derive", [Value::Snapshot(s), Value::RulePlan(p)]) => {
            Value::Derivation(Rc::new(Derivation::optimized(s.clone(), p, budget)?))
        }
        ("derive", [Value::Snapshot(s), Value::Theory(t)]) => {
            Value::Derivation(Rc::new(Derivation::run(s.clone(), t.clone(), budget)?))
        }
        ("derive", [Value::Question(view), Value::Theory(t)]) => {
            Value::Question(Box::new(view.derive(t.clone())?))
        }
        // A shortcut only speeds up the search. The base rules define the result.
        ("derive", [Value::Question(view), Value::RulePlan(p)]) => {
            Value::Question(Box::new(view.derive(p.base().clone())?))
        }
        ("conclusions", [Value::Question(run)]) => Value::Question(Box::new(run.conclusions()?)),
        ("evidenceFor", [Value::Question(run), triple]) => {
            Value::Question(Box::new(run.evidence(row(triple)?)?))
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
        ("assembleCode", [Value::Syntax(tree), Value::Derivation(d)]) => {
            Value::String(crate::compiler::encode(tree, d)?.into())
        }
        ("verifyCode", [Value::String(src), Value::String(wire)]) => {
            Value::VerifiedCode(Rc::new(ebo_code::verify(src, wire.as_bytes())?))
        }
        ("executeCode", [Value::VerifiedCode(code)]) => match code.evaluate()? {
            ebo_code::Scalar::Bool(b) => Value::Bool(b),
            ebo_code::Scalar::Int(n) => Value::from_atom(crate::exact::Atom::Num(
                crate::exact::Number::from_integer(n),
            )),
        },
        ("parseProgram", [Value::String(text)]) => {
            Value::ResourceSyntax(Rc::new(crate::syntax_graph::ResourceSyntax::program(text)?))
        }
        ("invokeScoped", [Value::Record(request)]) => super::invoke_scoped(request)?,
        ("reviseProgram", [Value::Graph(graph), Value::List(edits)]) => {
            Value::Graph(Rc::new(super::graph_program::revise(graph, edits)?))
        }
        (
            "invokeGraph",
            [
                Value::Graph(graph),
                Value::String(name),
                Value::List(args),
                Value::Record(contract),
            ],
        ) => super::graph_program::invoke(graph, name, args, contract)?,
        ("parseExpression", [Value::String(text)]) => Value::ResourceSyntax(Rc::new(
            crate::syntax_graph::ResourceSyntax::expression(text)?,
        )),
        ("syntaxText", [Value::ResourceSyntax(tree)]) => Value::String(tree.text().into()),
        ("parseSource", [Value::String(src)]) => {
            Value::Syntax(Rc::new(crate::syntax_graph::Syntax::parse(src)?))
        }
        ("syntaxRoot", [Value::ResourceSyntax(tree)]) => Value::Iri(std::sync::Arc::new(tree.id())),
        ("reflect", [Value::ResourceSyntax(tree)]) => Value::Graph(Rc::new(tree.reflect())),
        ("syntaxRoot", [Value::Syntax(tree)]) => Value::Iri(tree.nodes()[tree.root()].id.clone()),
        ("reflect", [Value::Syntax(tree)]) => Value::Graph(Rc::new(tree.reflect())),
        ("reflect", [Value::Clause(c)]) => Value::Graph(Rc::new(c.reflect())),
        ("reflect", [Value::Theory(t)]) => Value::Graph(Rc::new(t.reflect())),
        ("reflect", [Value::Evidence(e)]) => Value::Graph(Rc::new(e.reflect())),
        ("reflect", [Value::Derivation(run)]) => Value::Graph(Rc::new(run.reflect())),
        (
            "reflect",
            [
                Value::Explanation {
                    negative: false,
                    rows,
                    key,
                },
            ],
        ) => Value::Graph(Rc::new(crate::logic::explain(
            rows,
            &key.iter().cloned().map(Some).collect::<Vec<_>>(),
        )?)),
        ("reflect", [Value::Explanations { rows, selection }]) => {
            Value::Graph(Rc::new(crate::logic::explain(rows, selection)?))
        }
        (
            "reflect",
            [Value::Traversal(_) | Value::Calculation { .. } | Value::Explanation { .. }],
        ) => {
            return Err(
                "reflect accepts why over rows, cards or a watch, not whyNot, a path or a calculation"
                    .into(),
            );
        }
        _ => return Err(format!("unsupported arguments to {name}")),
    })
}

/// The syntax of these files as RDF, with what each name in it means.
pub fn code(program: &ebo_modules::Program, files: &[ebo_modules::ModuleId]) -> Data {
    let dataset = Dataset::from_triples(program.code(files));
    Data::new("code".into(), dataset)
}

impl Engine<'_> {
    /// What a program, a file, a function or a standard name says about itself.
    fn describe(&self, value: &Value) -> Option<String> {
        let program = self.program;
        let file = |id: &Instance| program.root_module(self.module_of(*id));
        let (mut facts, definitions) = match value {
            Value::Module(id) => {
                let file = file(id);
                let definitions = program.definitions_in(file).collect();
                (program.reflect(&[file]), definitions)
            }
            // `src`, `project` or `packages` on its own stands for every linked file.
            Value::ResourceRoot(..) => {
                let files = program.files();
                let definitions = files.iter().flat_map(|&f| program.definitions_in(f));
                (program.reflect(&files), definitions.collect())
            }
            Value::Function(_, id) => (program.reflect_binding(*id), BTreeSet::from([*id])),
            Value::Native(Native::Namespace(path)) => return library::facts(path),
            Value::Native(Native::Declaration(name)) => return library::facts_of(name),
            _ => return None,
        };
        for (id, kind) in crate::static_check::analyze(program).kinds() {
            if definitions.contains(&id) {
                let subject = program.definition_iri(id);
                let is = match program.binding(id).kind {
                    KindOfBinding::Function => "returns",
                    _ => "type",
                };
                facts.push_str(&format!("{subject} <urn:ebo:doc:{is}> \"{kind}\".\n"));
            }
        }
        Some(facts)
    }

    pub(super) fn logic(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let values = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        if matches!(
            name,
            "executionContext"
                | "evaluate"
                | "branch"
                | "inspectContext"
                | "resourceRead"
                | "resourcePage"
                | "emitValue"
        ) {
            let mut named = super::Fields::default();
            for (key, expr) in &args.named {
                named.insert(key.to_string(), self.eval(env, expr)?);
            }
            return self
                .context_operation(name, &values, &named)
                .map_err(|e| self.error(env, node, "K001", e));
        }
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
        if let Some(n) = args.named.get("semantic")
            && matches!(self.eval(env, n)?, Value::Bool(true))
        {
            if !matches!(values.as_slice(), [Value::ResourceRoot(..)])
                || args.named.contains_key("code")
            {
                return Err(self.error(
                    env,
                    node,
                    "K001",
                    "use reflect(src, semantic: true) for the linked program",
                ));
            }
            let triples = crate::static_check::semantic_graph(self.program);
            return Ok(self.own_graph(
                env,
                Data::new("semantic".into(), Dataset::from_triples(triples)),
            ));
        }
        if let Some(n) = args.named.get("code")
            && matches!(self.eval(env, n)?, Value::Bool(true))
        {
            let files = match values.as_slice() {
                [Value::Module(id)] => vec![self.program.root_module(self.module_of(*id))],
                [Value::ResourceRoot(..)] => self.program.files(),
                _ => {
                    let message = "code describes a module, or src for every linked file";
                    return Err(self.error(env, node, "K001", message));
                }
            };
            return Ok(self.own_graph(env, code(self.program, &files)));
        }
        if name == "reflect"
            && let [value] = values.as_slice()
            && let Some(facts) = self.describe(value)
        {
            let dataset = Dataset::parse(&facts)
                .map_err(|_| self.error(env, node, "K001", "the description is not RDF"))?;
            return Ok(self.own_graph(env, Data::new("reflection".into(), dataset)));
        }
        let value = apply(name, &values, budget).map_err(|e| self.error(env, node, "K001", e))?;
        Ok(match value {
            Value::Graph(data) => self.own_graph(env, Rc::unwrap_or_clone(data)),
            other => other,
        })
    }
}
