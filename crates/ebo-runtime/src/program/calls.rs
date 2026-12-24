use super::{Engine, Env, Value, fast::Quick};
use crate::types::Type;
use ebo_modules::{BindingId, ModuleId, Problem, Result};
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
        "keyedScores" => (3, &["context"]),
        "edge" => (1, &["source", "target"]),
        "transitive" | "closure" => (1, &["carrier"]),
        "view" => (2, &["denied", "unavailable"]),
        "known" | "complete" | "unique" => (1, &[]),
        "exists" if positional == 1 => (1, &[]),
        "otherwise" | "subjects" => (2, &[]),
        "Cardinality" => (3, &[]),
        "identity" | "location" | "properties" | "validators" | "describe" | "editor"
        | "numericFields" => (1, &[]),
        "schema" | "exports" | "syntax" => (1, &[]),
        "dataset" => (positional.max(1), &[]),
        "selectGraph" if positional == 2 => (2, &[]),
        "selectGraph" => (1, &[]),
        "observe" if positional == 1 => (1, &[]),
        "observe" if positional == 3 => (3, &[]),
        "observe" => (2, &[]),
        "instantiate" | "vocabulary" | "mergeExports" | "load" | "intersectAll" => (1, &[]),
        "checkTypes" if positional == 3 => (3, &[]),
        "max" | "min" if positional == 2 => (2, &[]),
        "sameInstance" | "isomorphic" | "moduleOf" | "candidates" | "remove" | "add" | "match"
        | "checkTypes" | "map" => (2, &[]),
        "snapshot" => (1, &["infer", "named", "complete", "incremental", "shapes"]),
        "materialize" => (2, &["named", "complete", "incremental"]),
        "validate" | "conforms" if positional == 1 => (1, &[]),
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
            return super::features::signature(name)
                .or_else(|| super::ad::adapter::signature(name))
                .or_else(|| super::training::signature(name, positional))
                .or_else(|| super::ad::signature(name, positional))
                .or_else(|| super::linalg::signature(name, positional))
                .or_else(|| super::ordered::signature(name, positional))
                .or_else(|| super::portable::signature(name))
                .or_else(|| super::stream::signature(name, positional))
                .or_else(|| super::labeled::signature(name))
                .or_else(|| super::transformer::signature(name, positional))
                .or_else(|| super::binary::signature(name, positional))
                .or_else(|| super::columns::signature(name))
                .or_else(|| super::logic::signature(name))
                .or_else(|| super::discovery::signature(name))
                .or_else(|| super::cards::signature(name))
                .or_else(|| super::computation::signature(name))
                .or_else(|| super::tensor::signature(name))
                .or_else(|| super::neural::signature(name));
        }
    })
}

/// How the last step of a function ends.
enum Tail {
    Done(Value),
    /// Continue with this function in this frame.
    Jump(BindingId, Env),
}

fn arms(node: &Node, is_if: impl Fn(&Node) -> bool) -> Option<Vec<Node>> {
    let mut parts: Vec<_> = node.children().collect();
    let choice = match node.kind() {
        Kind::Choice => true,
        Kind::Call if parts.len() == 4 => {
            let head = parts.remove(0);
            !parts
                .iter()
                .any(|n| matches!(n.kind(), Kind::NamedArgument | Kind::Spread))
                && is_if(&head)
        }
        _ => false,
    };
    choice.then_some(parts)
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
        if entry.explicit() {
            return Ok(());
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
        let mut expanded;
        let (env, head, args) = if node.children().any(|n| n.kind() == Kind::Spread) {
            expanded = env.clone();
            let (head, args) = self.unpack(&mut expanded, node)?;
            (&expanded, head, args)
        } else {
            let (head, args) = self.arguments(env, node)?;
            (env, head, args)
        };
        let token = head.first_token().unwrap();
        let name = token.text();
        if !self.program.module(self.module_of(env.instance)).explicit()
            && head.kind() == Kind::Reference
            && token.kind() == Kind::Name
            && !env.locals.contains_key(name)
            && !self
                .program
                .module(self.module_of(env.instance))
                .locals
                .contains_key(name)
        {
            return self.native_call(env, node, name, &args);
        }
        let target = self.eval(env, &head)?;
        if let Value::Iri(class) = target {
            return self.propose(env, node, &head, class, &args);
        }
        self.invoke(env, node, target, &args, None)
    }

    pub(super) fn native_call(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        self.check_builtin(env, node, name, args)?;
        // Native operators own their inputs. Tracing why(solve(...))
        // must not turn closed domain endpoints into symbolic terms.
        let saved = self.demand;
        if saved == super::Demand::Trace
            && !matches!(name, "if" | "require" | "at" | "max" | "min" | "signbit")
        {
            self.demand = super::Demand::Value;
        }
        let value = self.builtin(env, node, name, args);
        self.demand = saved;
        if !self.symbolic {
            return value;
        }
        value.map_err(|mut e| {
            if e.notes.is_empty() && e.code != "K001" {
                e.notes.push(format!(
                    "{name} may have no proof replay. The proof kernel supports {}",
                    crate::logic::replay::OPERATIONS
                ));
            }
            e
        })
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
        let target = self.call_target(env, node, target)?;
        let (mut frame, id, group) = match target {
            relation @ (Value::Relationship(_) | Value::Pattern(_)) => {
                let r = self.relationship(env, node, relation)?;
                let input = if let Some(mut values) = ready {
                    if values.len() != 1 {
                        return Err(self.error(
                            env,
                            node,
                            "G001",
                            "a relationship accepts one graph-bound argument",
                        ));
                    }
                    values.remove(0)
                } else {
                    self.signature(env, node, args, 1, &[])?;
                    self.eval(env, &args.positional[0])?
                };
                return self.apply_relation(env, node, &r, input);
            }
            Value::Native(ebo_modules::standard::Native::Declaration(name)) => {
                if let Some(values) = ready {
                    let mut frame = env.clone();
                    frame.slots = values;
                    let args = Args {
                        positional: (0..frame.slots.len())
                            .map(ebo_syntax::argument_slot)
                            .collect(),
                        named: BTreeMap::new(),
                    };
                    return self.native_call(&frame, node, &name, &args);
                }
                return self.native_call(env, node, &name, args);
            }
            Value::Function(instance, id) => (
                Env {
                    instance,
                    ..Env::default()
                },
                id,
                0,
            ),
            Value::Remembered(memo) => return self.recall(env, node, &memo, args, ready),
            Value::Partial(p) => (p.frame.clone(), p.binding, p.group),
            Value::Unary(_) | Value::Lambda(_) | Value::Gradient(_) | Value::Jacobian(_) => {
                self.signature(env, node, args, 1, &[])?;
                let x = match ready {
                    Some(mut xs) => xs.pop().unwrap(),
                    None => self.eval(env, &args.positional[0])?,
                };
                return self.unary_call(env, node, &target, x);
            }
            Value::Compiled(f) => {
                self.signature(env, node, args, f.arity(), &[])?;
                let values = match ready {
                    Some(values) => values,
                    None => args
                        .positional
                        .iter()
                        .map(|n| self.eval(env, n))
                        .collect::<Result<Vec<_>>>()?,
                };
                return self.closure(env, node, &f, values);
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
        let implicit = args
            .named
            .is_empty()
            .then(|| crate::inferred_parameter(self.program, b, args.positional.len()))
            .flatten();
        let skip = usize::from(implicit.is_some());
        let args_by_name;
        let ordered = if args.named.is_empty() {
            self.signature(env, node, args, params.children().count() - skip, &[])?;
            &args.positional
        } else {
            let mut named = args.named.clone();
            let mut ordered = args.positional.clone();
            if ordered.len() > params.children().count() {
                return Err(self.error(env, node, "P001", "too many positional arguments"));
            }
            for param in params.children().skip(ordered.len()) {
                let token = param.first_token().unwrap();
                ordered.push(named.remove(token.text()).ok_or_else(|| {
                    self.error(
                        env,
                        node,
                        "P001",
                        format!("missing argument {}", token.text()),
                    )
                })?);
            }
            if let Some((name, site)) = named.first_key_value() {
                return Err(self.error(
                    env,
                    site,
                    "P001",
                    format!("unknown or duplicate argument {name}"),
                ));
            }
            args_by_name = ordered;
            &args_by_name
        };
        for (i, (param, arg)) in params.children().skip(skip).zip(ordered).enumerate() {
            let token = param.first_token().unwrap();
            let annotation = param.first_child();
            let mut value = match &ready {
                Some(values) => values[i].clone(),
                None if i == 0 && implicit.is_some() => self.eval(env, arg)?,
                None => self.argument(env, arg, &frame, annotation.as_ref())?,
            };
            if i == 0
                && let Some(name) = &implicit
            {
                let ty = infer_type(&value).ok_or_else(|| {
                    self.error(env, arg, "T003", "supply an explicit type for this value")
                })?;
                frame.locals.insert(name.clone(), Value::Type(ty));
            }
            if let Some(ann) = annotation {
                self.enforce(&frame, &ann, &mut value, token.text())
                    .map_err(|mut e| {
                        e.notes.push(format!("argument at {}", self.site(env, arg)));
                        e
                    })?;
            }
            frame.locals.insert(token.text(), value);
        }
        if groups.next().is_some() {
            return Ok(Value::Partial(Rc::new(super::Partial {
                frame,
                binding: id,
                group: group + 1,
            })));
        }
        if group == 0
            && implicit.is_none()
            && let Some(mut value) = self.compiled(&frame, id, &params)
        {
            if self.vm.is_some() {
                return Ok(value);
            }
            // The report records the result's check and names the value.
            if let Some(a) = b.annotation() {
                self.enforce(&frame, &a, &mut value, b.name.text())?
            }
            return self.preserve_contracts(&frame, &b.body().unwrap(), value.label(b.name.text()));
        }
        if group == 0 && implicit.is_none() {
            match self.quick(&frame, id, &params) {
                Quick::Unknown => {}
                Quick::Fails(mut problem, blamed) => {
                    if let Some(id) = blamed {
                        self.called(&mut problem, id, env, node);
                    }
                    return Err(problem);
                }
                Quick::Again => {
                    let slow = std::mem::replace(&mut self.slow, true);
                    let answer = self.run_body(env, node, frame, id, group);
                    self.slow = slow;
                    return answer;
                }
                Quick::Answer(mut value) => {
                    if let Some(a) = b.annotation() {
                        self.enforce(&frame, &a, &mut value, b.name.text())?
                    }
                    let value = value.label(b.name.text());
                    return self.preserve_contracts(&frame, &b.body().unwrap(), value);
                }
            }
        }
        self.run_body(env, node, frame, id, group)
    }

    /// Evaluate the body of a function whose parameters are bound in `frame`.
    fn run_body(
        &mut self,
        env: &Env,
        node: &Node,
        mut frame: Env,
        mut id: BindingId,
        group: usize,
    ) -> Result<Value> {
        let b = self.program.binding(id);
        // Only jump between module functions with no captured parameter groups.
        // Differentiation and symbolic values keep their original call path.
        let mut b = b;
        let result_type = |binding: &ebo_modules::Binding| {
            binding
                .annotation()
                .and_then(|a| self.primitive(&frame, &a.first_child()?))
        };
        let common = result_type(b);
        if group == 0
            && !self.differentiating
            && self.tape.is_none()
            && self.suspended == 0
            && (b.annotation().is_none() || common.is_some())
            && common != Some(Type::Primitive("Type"))
        {
            let mut remaining = self.loop_limit;
            loop {
                let body = b.body().unwrap();
                if !self.jumps(b.owner, &body)
                    || frame
                        .locals
                        .values()
                        .any(|v| matches!(v, Value::Residual(_)))
                {
                    break;
                }
                match self.tail(&frame, &frame, &body, &common)? {
                    Tail::Jump(..) if remaining == 0 => {
                        return Err(self.error(env, node, "M008", "tail call budget exhausted"));
                    }
                    Tail::Jump(callee, next) => {
                        remaining -= 1;
                        id = callee;
                        b = self.program.binding(id);
                        frame = next;
                        // A long loop moves to the compact form midway.
                        let params = b
                            .statement
                            .children()
                            .find(|n| n.kind() == Kind::Parameters)
                            .unwrap();
                        match self.quick(&frame, callee, &params) {
                            Quick::Unknown | Quick::Again => {}
                            Quick::Fails(mut problem, blamed) => {
                                if let Some(id) = blamed {
                                    self.called(&mut problem, id, env, node);
                                }
                                return Err(problem);
                            }
                            Quick::Answer(mut value) => {
                                if let Some(a) = b.annotation() {
                                    self.enforce(&frame, &a, &mut value, b.name.text())?
                                }
                                let value = value.label(b.name.text());
                                return self.preserve_contracts(&frame, &b.body().unwrap(), value);
                            }
                        }
                    }
                    Tail::Done(mut result) => {
                        if let Some(a) = b.annotation() {
                            self.enforce(&frame, &a, &mut result, b.name.text())?
                        }
                        return self.preserve_contracts(&frame, &body, result.label(b.name.text()));
                    }
                }
            }
        }
        self.argument(&frame, &b.body().unwrap(), &frame, b.annotation().as_ref())
            .and_then(|mut value| {
                if let Some(ann) = b.annotation() {
                    self.enforce(&frame, &ann, &mut value, b.name.text())?
                }
                self.preserve_contracts(&frame, &b.body().unwrap(), value.label(b.name.text()))
            })
            .map_err(|mut e| {
                self.called(&mut e, id, env, node);
                e
            })
    }

    /// Name a call that led to a problem.
    pub(super) fn called(&self, e: &mut Problem, id: BindingId, env: &Env, node: &Node) {
        // Deep recursion would list the same call thousands of times.
        match e.notes.len() {
            0..16 => e.notes.push(format!(
                "calling {} at {}",
                self.program.binding(id).name.text(),
                self.site(env, node)
            )),
            16 => e.notes.push("and earlier calls".into()),
            _ => {}
        }
    }

    /// Whether a function body can end in a call to a function of its module.
    pub(super) fn jumps(&self, owner: ModuleId, body: &Node) -> bool {
        let place = (owner, body.clone());
        if let Some(&known) = self.tails.borrow().get(&place) {
            return known;
        }
        let mut found = false;
        let mut open = vec![place.clone()];
        while let Some((scope, node)) = open.pop() {
            let is_if = |head: &Node| self.program.native(scope, head).as_deref() == Some("if");
            if let Some(parts) = arms(&node, is_if) {
                open.extend(parts.into_iter().skip(1).map(|arm| (scope, arm)));
            } else if node.kind() == Kind::Block {
                let child = self.program.module(scope).blocks[&node.text_range()];
                open.extend(self.block_result(child).map(|result| (child, result)));
            } else if node.kind() == Kind::Call {
                found |= self.jump_target(scope, owner, &node).is_some();
            }
        }
        self.tails.borrow_mut().insert(place, found);
        found
    }

    /// The function that a call names, when it belongs to module `owner` and
    /// takes one group of parameters.
    fn jump_target(&self, scope: ModuleId, owner: ModuleId, call: &Node) -> Option<BindingId> {
        let head = call.first_child()?;
        if head.kind() != Kind::Reference {
            return None;
        }
        let id = self
            .program
            .lexical(scope, head.first_token()?.text(), call)
            .ok()??;
        let callee = self.program.binding(id);
        let groups = callee.statement.children();
        let groups = groups.filter(|n| n.kind() == Kind::Parameters).count();
        (callee.owner == owner && groups == 1).then_some(id)
    }

    /// Evaluate `node`, the last step of the function that runs in `home`.
    /// `env` is `home` or a block inside it.
    fn tail(&mut self, home: &Env, env: &Env, node: &Node, common: &Option<Type>) -> Result<Tail> {
        if let Some(mut parts) = self.arms(env, node) {
            return match self.eval(env, &parts[0])? {
                Value::Bool(yes) => {
                    let arm = parts.swap_remove(if yes { 1 } else { 2 });
                    self.tail(home, env, &arm, common)
                }
                other => self
                    .conditional_value(env, node, &parts, other)
                    .map(Tail::Done),
            };
        }
        if node.kind() == Kind::Block {
            let child =
                self.program.module(self.module_of(env.instance)).blocks[&node.text_range()];
            if self.block_result(child).is_some() {
                return self.block_with(
                    env,
                    node,
                    |engine, inside, result| engine.tail(home, inside, result, common),
                    |step, out| match step {
                        Tail::Done(value) => value.reach(out),
                        Tail::Jump(_, next) => next.reach(out),
                    },
                );
            }
        }
        if node.kind() == Kind::Call
            && let Some((callee, args)) = self.jump_arguments(home, env, node, common)
        {
            let mut next = Env {
                instance: home.instance,
                ..Env::default()
            };
            for (param, arg) in args {
                let token = param.first_token().unwrap();
                let ann = param.first_child();
                let mut v = self.argument(env, &arg, &next, ann.as_ref())?;
                if let Some(a) = ann {
                    self.enforce(&next, &a, &mut v, token.text())?;
                }
                next.locals.insert(token.text().to_owned(), v);
            }
            return Ok(Tail::Jump(callee, next));
        }
        self.eval(env, node).map(Tail::Done)
    }

    /// The callee and its arguments by parameter, or `None` to make an
    /// ordinary call, which also reports any mistake in the arguments.
    fn jump_arguments(
        &self,
        home: &Env,
        env: &Env,
        call: &Node,
        common: &Option<Type>,
    ) -> Option<(BindingId, Vec<(Node, Node)>)> {
        let owner = self.module_of(home.instance);
        let id = self.jump_target(self.module_of(env.instance), owner, call)?;
        let head = call.first_child()?.first_token()?;
        // A parameter with the same name hides the function.
        let mut scope = env;
        loop {
            if scope.locals.contains_key(head.text()) {
                return None;
            }
            if scope.instance == home.instance {
                break;
            }
            scope = self.captures.get(&scope.instance)?;
        }
        let callee = self.program.binding(id);
        let result = callee.annotation();
        let same = match common {
            None => result.is_none(),
            Some(_) => result.and_then(|a| self.primitive(home, &a.first_child()?)) == *common,
        };
        if !same {
            return None;
        }
        let params = callee
            .statement
            .children()
            .find(|n| n.kind() == Kind::Parameters)?;
        let mut args: Vec<_> = call.children().skip(1).collect();
        let count = params.children().count();
        if args.len() != count || args.iter().any(|a| a.kind() == Kind::Spread) {
            return None;
        }
        let first = args
            .iter()
            .position(|a| a.kind() == Kind::NamedArgument)
            .unwrap_or(count);
        let mut named = args.split_off(first);
        let mut pairs = Vec::with_capacity(count);
        for (i, param) in params.children().enumerate() {
            let arg = if i < first {
                args[i].clone()
            } else {
                let name = param.first_token()?;
                let at = named.iter().position(|a| {
                    a.kind() == Kind::NamedArgument
                        && a.first_token().is_some_and(|t| t.text() == name.text())
                })?;
                named.swap_remove(at).first_child()?
            };
            pairs.push((param, arg));
        }
        Some((id, pairs))
    }

    /// The test, value and remainder of a choice, or of its form if(a, b, c).
    fn arms(&self, env: &Env, node: &Node) -> Option<Vec<Node>> {
        arms(node, |head| {
            self.native_name(env, head).as_deref() == Some("if")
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
        if matches!(
            name,
            "identity"
                | "location"
                | "properties"
                | "validators"
                | "describe"
                | "editor"
                | "numericFields"
        ) {
            return self.resource_metadata(env, node, name, &args.positional[0]);
        }
        if name == "schema" {
            let Value::Module(instance) = self.eval(env, &args.positional[0])? else {
                return Err(self.error(env, node, "G003", "schema expects a module"));
            };
            return self.schema_graph(instance);
        }
        if matches!(
            name,
            "view"
                | "edge"
                | "subjects"
                | "transitive"
                | "closure"
                | "known"
                | "complete"
                | "unique"
                | "otherwise"
                | "Cardinality"
        ) || (name == "exists" && args.positional.len() == 1)
        {
            return self.traversal_builtin(env, node, name, args);
        }
        if name == "keyedScores" {
            return self.keyed_scores(env, node, args);
        }
        if super::features::signature(name).is_some() {
            return self.feature_builtin(env, node, name, args);
        }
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
        if matches!(name, "dataset" | "exports" | "syntax" | "selectGraph") {
            return self.facet(env, node, name, args);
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
        if super::columns::signature(name).is_some() {
            let xs = args
                .positional
                .iter()
                .map(|n| self.eval(env, n))
                .collect::<Result<Vec<_>>>()?;
            return super::columns::apply(name, &xs).map_err(|e| self.error(env, node, "B001", e));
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
        if super::portable::signature(name).is_some() {
            let xs = args
                .positional
                .iter()
                .map(|n| self.eval(env, n))
                .collect::<Result<Vec<_>>>()?;
            return super::portable::apply(name, &xs).map_err(|e| self.error(env, node, "K001", e));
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
            ("instantiate", [Value::Module(instance)]) => Ok(self.instantiate_resource(*instance)),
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
                let mut lists = Vec::with_capacity(parts.len());
                for part in parts {
                    let Value::List(values) = part else {
                        return Err(self.error(env, node, "M007", "expected only lists"));
                    };
                    lists.push(values);
                }
                if lists.iter().map(|xs| xs.len()).sum::<usize>() > super::LIST_LIMIT {
                    return Err(self.error(
                        env,
                        node,
                        "M007",
                        format!("list concatenation exceeds {} elements", super::LIST_LIMIT),
                    ));
                }
                Ok(Value::List(lists[0].clone().followed_by(&lists[1..])))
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
                Ok(Value::String(s.into()))
            }
            ("mergeExports", [Value::List(members)])
                if members.iter().all(|v| {
                    matches!(
                        v,
                        Value::Module(_)
                            | Value::Projection(..)
                            | Value::Native(ebo_modules::standard::Native::Namespace(_))
                            | Value::Record(_)
                            | Value::Vocabulary(_)
                            | Value::Namespace(_)
                            | Value::Single { .. }
                    )
                }) =>
            {
                Ok(Value::Namespace(members.to_vec()))
            }
            ("moduleOf", [Value::String(key), v]) if !key.is_empty() && !key.contains("::") => {
                Ok(Value::Single {
                    name: Box::new(key.to_string()),
                    value: Rc::new(v.clone()),
                    origin: Box::new(self.site(env, node)),
                })
            }
            ("candidates", [ns, Value::String(key)]) if !key.is_empty() && !key.contains("::") => {
                self.candidates(env, node, ns, key).map(Value::Candidates)
            }
            _ => Err(self.error(env, node, "M007", format!("invalid arguments to {name}"))),
        }
    }
}
impl Engine<'_> {
    /// Evaluate each spread once. Other arguments keep their syntax for lazy
    /// built-ins, graph selectors and type constructors.
    fn unpack(&mut self, env: &mut Env, node: &Node) -> Result<(Node, Args)> {
        let mut children = node.children();
        let head = children.next().unwrap();
        let dataset = self.native_name(env, &head).as_deref() == Some("dataset");
        let mut args = Args {
            positional: Vec::new(),
            named: BTreeMap::new(),
        };
        for item in children {
            let mut values = Vec::new();
            match item.kind() {
                Kind::Spread => {
                    let source = self.eval(env, &item.first_child().unwrap())?;
                    let mut slot = |value| {
                        let n = ebo_syntax::argument_slot(env.slots.len());
                        env.slots.push(value);
                        n
                    };
                    match source {
                        data @ (Value::Graph(_) | Value::Module(_)) if dataset => {
                            values.push((None, slot(data)))
                        }
                        Value::Tuple(vs) => values.extend(vs.into_iter().map(|v| (None, slot(v)))),
                        Value::Record(fields) => {
                            values.extend(fields.into_iter().map(|(k, v)| (Some(k), slot(v))))
                        }
                        other => {
                            return Err(self.error(
                                env,
                                &item,
                                "R003",
                                format!("cannot unpack {} as arguments", other.kind()),
                            ));
                        }
                    }
                }
                Kind::NamedArgument => values.push((
                    Some(item.first_token().unwrap().text().to_owned()),
                    item.first_child().unwrap(),
                )),
                _ => values.push((None, item.clone())),
            }
            for (label, value) in values {
                if let Some(label) = label {
                    if args.named.insert(label.clone(), value).is_some() {
                        return Err(self.error(
                            env,
                            &item,
                            "R003",
                            format!("duplicate argument {label}"),
                        ));
                    }
                } else if args.named.is_empty() {
                    args.positional.push(value);
                } else {
                    return Err(self.error(
                        env,
                        &item,
                        "R003",
                        "positional arguments must precede labels",
                    ));
                }
            }
        }
        Ok((head, args))
    }
}

fn infer_type(v: &Value) -> Option<Type> {
    use Type;
    Some(match v {
        Value::Bool(_) => Type::Primitive("Bool"),
        Value::Integer(_) => Type::Primitive("Int"),
        Value::String(_) => Type::Primitive("String"),
        Value::Iri(_) => Type::Primitive("IRI"),
        Value::Graph(_) => Type::Primitive("Graph"),
        Value::Bytes(_) => Type::Primitive("Bytes"),
        Value::Tuple(xs) => Type::Tuple(
            xs.iter()
                .map(infer_type)
                .collect::<Option<Vec<_>>>()?
                .into(),
        ),
        Value::Record(xs) => Type::Product(Rc::new(
            xs.iter()
                .map(|(k, v)| Some((k.clone(), infer_type(v)?)))
                .collect::<Option<_>>()?,
        )),
        _ => return None,
    })
}
