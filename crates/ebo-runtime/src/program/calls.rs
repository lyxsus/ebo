use super::{Engine, Env, Value};
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use oxrdf::NamedNode;
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

/// Keep column selectors and labels as syntax until the operator has
/// checked its input schema. An ordinary function always receives values.
pub(super) struct Args {
    pub positional: Vec<Node>,
    pub named: BTreeMap<String, Node>,
}

/// Positional arity and allowed labels for each native operation. Explanation
/// keys are resolved against the row schema at evaluation time.
pub(crate) fn builtin_signature(
    name: &str,
    positional: usize,
) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "observe" if positional == 1 => (1, &[]),
        "observe" if positional == 3 => (3, &[]),
        "observe" => (2, &[]),
        "instantiate" | "vocabulary" | "mergeExports" | "load" | "intersectAll" => (1, &[]),
        "checkTypes" if positional == 3 => (3, &[]),
        "max" if positional == 2 => (2, &[]),
        "sameInstance" | "isomorphic" | "moduleOf" | "candidates" | "remove" | "add" | "match"
        | "checkTypes" | "map" => (2, &[]),
        "snapshot" => (1, &["infer", "named", "complete", "incremental"]),
        "materialize" => (2, &["named", "complete", "incremental"]),
        "validate" | "conforms" => (2, &[]),
        "reportGraph" | "asserted" | "canonicalize" => (1, &[]),
        "equivalent" => (3, &[]),
        "atLeast" => (2, &["by", "distinct"]),
        "watch" => (2, &["by"]),
        "cards" if positional == 2 => (2, &[]),
        "advance" => (2, &[]),
        "current" | "verifyWatch" => (1, &[]),
        "project" => (positional.max(1), &[]),
        "concat" => (positional, &[]),
        "why" | "whyNot" => (1, &[]),
        _ => {
            return super::ad::adapter::signature(name)
                .or_else(|| super::training::signature(name, positional))
                .or_else(|| super::ad::signature(name, positional))
                .or_else(|| super::linalg::signature(name, positional))
                .or_else(|| super::ordered::signature(name, positional))
                .or_else(|| super::stream::signature(name, positional))
                .or_else(|| super::labeled::signature(name))
                .or_else(|| super::transformer::signature(name, positional))
                .or_else(|| super::binary::signature(name, positional))
                .or_else(|| super::logic::signature(name))
                .or_else(|| super::discovery::signature(name))
                .or_else(|| super::cards::signature(name))
                .or_else(|| super::computation::signature(name))
                .or_else(|| super::tensor::signature(name))
                .or_else(|| super::neural::signature(name));
        }
    })
}

impl Engine<'_> {
    pub(super) fn arguments(&self, env: &Env, node: &Node) -> Result<(Node, Args)> {
        let mut children = node.children();
        let head = children.next().unwrap();
        let mut args = Args {
            positional: Vec::new(),
            named: BTreeMap::new(),
        };
        for arg in children {
            if arg.kind() == Kind::NamedArgument {
                let name = arg.first_token().unwrap().text().to_owned();
                if args
                    .named
                    .insert(name.clone(), arg.first_child().unwrap())
                    .is_some()
                {
                    return Err(self.error(
                        env,
                        &arg,
                        "R003",
                        format!("duplicate argument {name}"),
                    ));
                }
            } else if args.named.is_empty() {
                args.positional.push(arg);
            } else {
                return Err(self.error(
                    env,
                    &arg,
                    "R003",
                    "positional arguments must precede labels",
                ));
            }
        }

        Ok((head, args))
    }

    /// Check direct entry calls before acquiring any graphs. Imported code,
    /// unused functions and calls through a parameter remain demand driven.
    pub(super) fn preflight(&self, env: &Env) -> Result<()> {
        let entry = self.program.module(0);
        if let Some((_, problem)) = crate::static_check::analyze(self.program)
            .diagnostics
            .into_iter()
            .find(|(site, _)| site.module == 0)
        {
            return Err(problem);
        }
        for root in entry.statements.iter().cloned().chain(
            self.program
                .bindings()
                .filter(|(_, b)| b.owner == 0 && b.kind == ebo_modules::KindOfBinding::Value)
                .filter_map(|(_, b)| b.body()),
        ) {
            for node in root.descendants().filter(|n| n.kind() == Kind::Call) {
                let (head, args) = self.arguments(env, &node)?;
                let token = head.first_token().unwrap();
                let name = token.text();
                if head.kind() == Kind::Reference
                    && token.kind() == Kind::Name
                    && !entry.locals.contains_key(name)
                    && !node.ancestors().any(|n| {
                        n.kind() == Kind::Lambda && n.first_token().unwrap().text() == name
                    })
                {
                    self.check_builtin(env, &node, name, &args)?;
                }
            }
        }
        Ok(())
    }

    fn check_builtin(&self, env: &Env, node: &Node, name: &str, args: &Args) -> Result<()> {
        let Some((n, labels)) = builtin_signature(name, args.positional.len()) else {
            return Err(self.error(
                env,
                node,
                "R001",
                format!("unknown function or unsupported call {name}"),
            ));
        };
        if matches!(name, "why" | "whyNot") {
            return if args.positional.len() == 1 {
                Ok(())
            } else {
                Err(self.error(
                    env,
                    node,
                    "R003",
                    "expected rows followed by a labelled key",
                ))
            };
        }
        if matches!(name, "reduce" | "substitute" | "encode") && args.positional.len() == 1 {
            return Ok(());
        }
        self.signature(env, node, args, n, labels)
    }

    pub(super) fn call(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let (head, args) = self.arguments(env, node)?;
        let token = head.first_token().unwrap();
        let name = token.text();
        if head.kind() == Kind::Reference
            && token.kind() == Kind::Name
            && !env.locals.contains_key(name)
            && !self
                .program
                .module(self.module_of(env.instance))
                .locals
                .contains_key(name)
        {
            self.check_builtin(env, node, name, &args)?;
            // Native operators own their inputs. Tracing why(solve(...))
            // must not turn closed domain endpoints into symbolic terms.
            let saved = self.demand;
            if saved == super::Demand::Trace && !matches!(name, "if" | "at" | "max" | "signbit") {
                self.demand = super::Demand::Value;
            }
            let value = self.builtin(env, node, name, &args);
            self.demand = saved;
            return value;
        }
        let target = self.eval(env, &head)?;
        self.invoke(env, node, target, &args, None)
    }

    // A partial application owns its defining instance and the earlier
    // parameter groups. The final result contract is checked only once.
    pub(super) fn invoke(
        &mut self,
        env: &Env,
        node: &Node,
        target: Value,
        args: &Args,
        ready: Option<Vec<Value>>,
    ) -> Result<Value> {
        let (mut frame, id, group) = match target {
            Value::Function(instance, id) => (
                Env {
                    instance,
                    ..Env::default()
                },
                id,
                0,
            ),
            Value::Partial(p) => (p.frame.clone(), p.binding, p.group),
            Value::Unary(_) | Value::Lambda(_) | Value::Gradient(_) | Value::Jacobian(_) => {
                self.signature(env, node, args, 1, &[])?;
                let x = match ready {
                    Some(mut xs) => xs.pop().unwrap(),
                    None => self.eval(env, &args.positional[0])?,
                };
                return self.unary_call(env, node, &target, x);
            }
            Value::Linear(precision, op) => {
                self.signature(env, node, args, op.arity(), &[])?;
                let values = match ready {
                    Some(values) => values,
                    None => args
                        .positional
                        .iter()
                        .map(|n| self.eval(env, n))
                        .collect::<Result<Vec<_>>>()?,
                };
                return super::tensor::linear(precision, op, &values)
                    .map_err(|e| self.fault(env, node, e));
            }
            _ => {
                return Err(self.error(
                    env,
                    node,
                    "M007",
                    format!("cannot call {}", target.kind()),
                ));
            }
        };
        let b = self.program.binding(id);
        let mut groups = b
            .statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .skip(group);
        let params = groups.next().unwrap();
        self.signature(env, node, args, params.children().count(), &[])?;
        for (i, (param, arg)) in params.children().zip(&args.positional).enumerate() {
            let token = param.first_token().unwrap();
            let annotation = param.first_child();
            let mut value = match &ready {
                Some(values) => values[i].clone(),
                None => self.argument(env, arg, &frame, annotation.as_ref())?,
            };
            if let Some(ann) = annotation {
                self.enforce(&frame, &ann, &mut value, token.text())
                    .map_err(|mut e| {
                        e.notes.push(format!("argument at {}", self.site(env, arg)));
                        e
                    })?;
            }
            frame.locals.insert(token.text().into(), value);
        }
        if groups.next().is_some() {
            return Ok(Value::Partial(Rc::new(super::Partial {
                frame,
                binding: id,
                group: group + 1,
            })));
        }
        self.argument(&frame, &b.body().unwrap(), &frame, b.annotation().as_ref())
            .and_then(|mut value| {
                if let Some(ann) = b.annotation() {
                    self.enforce(&frame, &ann, &mut value, b.name.text())?
                }
                self.preserve_contracts(&frame, &b.body().unwrap(), value.label(b.name.text()))
            })
            .map_err(|mut e| {
                e.notes.push(format!(
                    "calling {} at {}",
                    b.name.text(),
                    self.site(env, node)
                ));
                e
            })
    }

    pub(super) fn signature(
        &self,
        env: &Env,
        node: &Node,
        args: &Args,
        n: usize,
        allowed: &[&str],
    ) -> Result<()> {
        if args.positional.len() != n {
            return Err(self.error(
                env,
                node,
                "P001",
                format!(
                    "expected {n} positional arguments, got {}",
                    args.positional.len()
                ),
            ));
        }
        for (label, arg) in &args.named {
            if !allowed.contains(&label.as_str()) {
                return Err(self.error(env, arg, "P001", format!("unexpected argument {label}")));
            }
        }
        Ok(())
    }

    fn builtin(&mut self, env: &Env, node: &Node, name: &str, args: &Args) -> Result<Value> {
        if super::ad::adapter::signature(name).is_some() {
            return self.adapter_builtin(env, node, name, args);
        }
        if super::training::signature(name, args.positional.len()).is_some() {
            return self.training_builtin(env, node, name, args);
        }
        if super::ad::signature(name, args.positional.len()).is_some() {
            return self.ad_builtin(env, node, name, args);
        }
        if super::linalg::signature(name, args.positional.len()).is_some() {
            return self.numerical_builtin(env, node, name, args);
        }
        if super::ordered::signature(name, args.positional.len()).is_some() {
            return self.ordered_builtin(env, node, name, args);
        }
        if super::stream::signature(name, args.positional.len()).is_some() {
            return self.stream_builtin(env, node, name, args);
        }
        if super::labeled::signature(name).is_some() {
            return self.labeled_builtin(env, node, name, args);
        }
        if name == "observe" {
            return self.observe(env, node, args);
        }
        if super::transformer::signature(name, args.positional.len()).is_some() {
            return self.transformer(env, node, name, args);
        }
        if super::binary::signature(name, args.positional.len()).is_some() {
            return self.binary_builtin(env, node, name, args);
        }
        if super::logic::signature(name).is_some() {
            return self.logic(env, node, name, args);
        }
        if super::discovery::signature(name).is_some() {
            return self.discover(env, node, name, args);
        }
        if super::cards::signature(name).is_some() {
            return self.cards(env, node, name, args);
        }
        if super::neural::signature(name).is_some() {
            return self.neural(env, node, name, args);
        }
        if super::tensor::signature(name).is_some() {
            return self.tensor(env, node, name, args);
        }
        if super::computation::signature(name).is_some() {
            return self.computation(env, node, name, args);
        }
        if !matches!(
            name,
            "instantiate"
                | "vocabulary"
                | "mergeExports"
                | "sameInstance"
                | "isomorphic"
                | "moduleOf"
                | "candidates"
                | "concat"
        ) {
            return self.query(env, node, name, args);
        }
        let values = args
            .positional
            .iter()
            .map(|v| self.eval(env, v))
            .collect::<Result<Vec<_>>>()?;
        match (name, values.as_slice()) {
            ("instantiate", [Value::Module(instance)]) => {
                let id = self.instances.len();
                self.instances.push(self.module_of(*instance));
                Ok(Value::Module(id))
            }
            ("sameInstance", [Value::Module(a), Value::Module(b)]) => Ok(Value::Bool(a == b)),
            ("isomorphic", [Value::Graph(a), Value::Graph(b)]) => {
                Ok(Value::Bool(a.dataset.is_isomorphic_to(&b.dataset)))
            }
            ("vocabulary", [Value::Iri(i)]) => Ok(Value::Vocabulary(i.clone())),
            ("vocabulary", [Value::String(s)]) => NamedNode::new(s.as_str())
                .map(|i| Value::Vocabulary(Arc::new(i)))
                .map_err(|e| {
                    self.error(env, node, "M007", format!("invalid vocabulary base ({e})"))
                }),
            ("concat", parts)
                if matches!(parts.first(), Some(Value::Dense(_) | Value::Bytes(_))) =>
            {
                super::binary::concat(parts).map_err(|e| self.error(env, node, "B001", e))
            }
            ("concat", parts) if matches!(parts.first(), Some(Value::List(_))) => {
                let mut joined = Vec::new();
                for part in parts {
                    let Value::List(values) = part else {
                        return Err(self.error(env, node, "M007", "expected only lists"));
                    };
                    if joined.len() + values.len() > 65536 {
                        return Err(self.error(
                            env,
                            node,
                            "M007",
                            "list concatenation exceeds 65536 elements",
                        ));
                    }
                    joined.extend_from_slice(values);
                }
                Ok(Value::List(joined))
            }
            ("concat", parts) if matches!(parts.first(), Some(Value::Shard(_))) => {
                let mut joined = vec![];
                for part in parts {
                    let Value::Shard(s) = part else {
                        return Err(self.error(env, node, "N001", "expected only scored shards"));
                    };
                    if joined.len() + s.len() > 1 << 20 {
                        return Err(self.error(env, node, "N001", "shard exceeds element budget"));
                    }
                    joined.extend(s.iter().cloned());
                }
                Ok(Value::Shard(joined.into()))
            }
            ("concat", parts) => {
                let mut s = String::new();
                for v in parts {
                    let Value::String(t) = v else {
                        return Err(self.error(env, node, "M007", "concat requires strings"));
                    };
                    s.push_str(t);
                }
                Ok(Value::String(s))
            }
            ("mergeExports", [Value::List(members)])
                if members.iter().all(|v| {
                    matches!(
                        v,
                        Value::Module(_)
                            | Value::Vocabulary(_)
                            | Value::Namespace(_)
                            | Value::Single { .. }
                    )
                }) =>
            {
                Ok(Value::Namespace(members.clone()))
            }
            ("moduleOf", [Value::String(key), v]) if !key.is_empty() && !key.contains("::") => {
                Ok(Value::Single {
                    name: key.clone(),
                    value: Rc::new(v.clone()),
                    origin: self.site(env, node),
                })
            }
            ("candidates", [ns, Value::String(key)]) if !key.is_empty() && !key.contains("::") => {
                self.candidates(env, node, ns, key).map(Value::Candidates)
            }
            _ => Err(self.error(env, node, "M007", format!("invalid arguments to {name}"))),
        }
    }
}
