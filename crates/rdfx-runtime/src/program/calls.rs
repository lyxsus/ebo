use super::{Engine, Env, Value};
use oxrdf::NamedNode;
use rdfx_modules::Result;
use rdfx_syntax::{Kind, Node};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

/// Keep column selectors and labels as syntax until the operator has
/// checked its input schema. An ordinary function always receives values.
pub(super) struct Args {
    pub positional: Vec<Node>,
    pub named: BTreeMap<String, Node>,
}

impl Engine<'_> {
    fn arguments(&self, env: &Env, node: &Node) -> Result<(Node, Args)> {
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
        for &id in entry.locals.values() {
            self.check_annotation(id)?;
        }
        for root in entry.statements.iter().cloned().chain(
            self.program
                .bindings()
                .filter(|(_, b)| b.owner == 0 && b.kind == rdfx_modules::KindOfBinding::Value)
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
        let (n, labels): (usize, &[&str]) = match name {
            "instantiate" | "vocabulary" | "mergeExports" | "load" | "intersectAll" => (1, &[]),
            "sameInstance" | "isomorphic" | "moduleOf" | "candidates" | "remove" | "match"
            | "checkTypes" | "map" => (2, &[]),
            "snapshot" => (1, &["infer", "named", "complete"]),
            "atLeast" => (2, &["by", "distinct"]),
            "project" if args.positional.is_empty() => {
                return Err(self.error(env, node, "P001", "project needs a pattern or rows"));
            }
            "project" | "concat" => (args.positional.len(), &[]),
            "why" | "whyNot" if args.positional.len() == 1 => return Ok(()),
            "why" | "whyNot" => {
                return Err(self.error(
                    env,
                    node,
                    "R003",
                    "expected rows followed by a labelled key",
                ));
            }
            _ => {
                return Err(self.error(
                    env,
                    node,
                    "R001",
                    format!("unknown function or unsupported call {name}"),
                ));
            }
        };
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
            return self.builtin(env, node, name, &args);
        }
        let target = self.eval(env, &head)?;
        let Value::Function(instance, id) = target else {
            return Err(self.error(env, &head, "M007", format!("cannot call {}", target.kind())));
        };
        let b = self.program.binding(id);
        let params = b.parameters();
        if b.statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .count()
            != 1
            || b.annotation().is_some()
            || params
                .iter()
                .any(|p| p.parent().unwrap().first_child().is_some())
        {
            return Err(self.program.error(
                b.owner,
                &b.statement,
                "R001",
                "M3 functions require a single unannotated parameter list",
            ));
        }
        self.signature(env, node, &args, params.len(), &[])?;
        let mut frame = Env {
            instance,
            ..Env::default()
        };
        for (param, arg) in params.iter().zip(&args.positional) {
            frame
                .locals
                .insert(param.text().to_owned(), self.eval(env, arg)?);
        }
        self.eval(&frame, &b.body().unwrap())
            .map(|v| v.label(b.name.text()))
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
