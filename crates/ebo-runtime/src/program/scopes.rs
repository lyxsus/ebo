use super::{Cached, Engine, Env, Instance, Value};
use ebo_modules::{BindingId, Result, standard::Native};
use ebo_syntax::{Kind, Node, labels};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

impl Engine<'_> {
    pub(super) fn native_value(native: Native) -> Value {
        if let Native::Declaration(name) = &native {
            if let Some(primitive) = crate::types::Type::primitive(name)
                && crate::exact::Domain::named(name).is_none()
            {
                return Value::Type(primitive.into());
            }
            if let Some(domain) = crate::exact::Domain::named(name) {
                return Value::Exact(Box::new(crate::exact::Atom::Domain(domain)));
            }
        }
        Value::Native(native)
    }

    pub(super) fn native_name(&self, env: &Env, node: &Node) -> Option<String> {
        if let Some(token) = node.first_token()
            && let Some(v) = env.locals.get(token.text())
        {
            return if let Value::Native(Native::Declaration(name)) = v {
                Some(name.to_string())
            } else {
                None
            };
        }
        // The answer depends only on the source, so each place asks once.
        let place = (self.module_of(env.instance), node.clone());
        if let Some(name) = self.natives.borrow().get(&place) {
            return name.clone();
        }
        let name = self.program.native(place.0, node);
        let mut natives = self.natives.borrow_mut();
        if natives.len() < 1 << 16 {
            natives.insert(place, name.clone());
        }
        name
    }

    pub(super) fn lexical_value(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
    ) -> Result<Option<Value>> {
        if name == "project"
            && (node.kind() == Kind::Lookup
                || matches!(
                    node.parent().map(|p| p.kind()),
                    Some(Kind::Destructure | Kind::Projection)
                ))
        {
            return Ok(Some(Value::ResourceRoot(
                env.instance,
                Box::new(name.into()),
            )));
        }
        let mut frame = env;
        loop {
            let m = self.program.module(self.module_of(frame.instance));
            if let Some(value) = frame.locals.get(name) {
                return Ok(Some(value.clone()));
            }
            if (m.locals.contains_key(name) || m.opens.contains_key(name))
                && let Some(id) =
                    self.program
                        .lexical(self.module_of(frame.instance), name, node)?
            {
                return self.force(frame.instance, id).map(Some);
            }
            if name == "self" && m.is_resource() {
                return Ok(Some(Value::Module(frame.instance)));
            }
            let Some(outer) = self.captures.get(&frame.instance) else {
                break;
            };
            frame = outer;
        }
        Ok(match name {
            "std" | "host" => Some(Value::Native(Native::Namespace(Box::new(name.into())))),
            "src" | "project" | "packages" => {
                Some(Value::ResourceRoot(env.instance, Box::new(name.into())))
            }
            _ => None,
        })
    }

    /// The expression that gives a block its value.
    pub(super) fn block_result(&self, block: ebo_modules::ModuleId) -> Option<Node> {
        let mut statements = self.program.module(block).statements.iter();
        statements
            .find(|n| n.kind() == Kind::ResultExpr)
            .map(|n| n.first_child().unwrap())
    }

    pub(super) fn block(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let child = self.program.module(self.module_of(env.instance)).blocks[&node.text_range()];
        if self.block_result(child).is_none() {
            return Ok(Value::Module(self.open_block(env, child)));
        }
        self.block_with(env, node, Self::eval, Value::reach)
    }

    fn open_block(&mut self, env: &Env, child: ebo_modules::ModuleId) -> Instance {
        let instance = self.instances.len();
        self.instances.push(child);
        if self.tape.is_some() {
            self.ad_frames.push(instance);
        }
        self.captures.insert(instance, env.clone());
        instance
    }

    /// Run the last expression of a block with `run`, then free the block.
    /// `reach` lists the instances that the outcome still needs.
    pub(super) fn block_with<T>(
        &mut self,
        env: &Env,
        node: &Node,
        run: impl FnOnce(&mut Self, &Env, &Node) -> Result<T>,
        reach: impl FnOnce(&T, &mut Vec<Instance>) -> super::values::Reach,
    ) -> Result<T> {
        let owner = self.module_of(env.instance);
        let child = self.program.module(owner).blocks[&node.text_range()];
        let instance = self.open_block(env, child);
        let frame = Env {
            instance,
            ..Env::default()
        };
        let result = self.block_result(child).expect("a block with a value");
        let (forced, opened) = (self.forced.len(), self.opened.len());
        let schemas = self.schemas.len();
        self.open_blocks += 1;
        let value = run(self, &frame, &result);
        self.open_blocks -= 1;
        // A tape releases its own blocks after it has read their numbers. An
        // opening or a schema made here may be shared with an outer scope.
        if let Ok(value) = &value
            && self.tape.is_none()
            && self.opened.len() == opened
            && self.schemas.len() == schemas
        {
            let mut todo = Vec::new();
            let reached = reach(value, &mut todo);
            self.finish_block(instance, forced, todo, reached);
        }
        if self.open_blocks == 0 {
            self.forced.clear();
        }
        value
    }

    /// Forget the instances made since `start` that neither the block's
    /// value nor an outer binding forced meanwhile can still reach.
    fn finish_block(
        &mut self,
        start: Instance,
        forced: usize,
        mut todo: Vec<Instance>,
        mut reached: super::values::Reach,
    ) {
        for key in self.forced[forced..].iter().filter(|key| key.0 < start) {
            reached = reached.and_then(|()| self.cache.get(key)?.value.reach(&mut todo));
        }
        let mut kept = BTreeSet::new();
        while let Some(i) = todo.pop() {
            if i < start || !kept.insert(i) {
                continue;
            }
            if let Some(env) = self.captures.get(&i) {
                reached = reached.and_then(|()| env.reach(&mut todo));
            }
            for key in self.forced[forced..].iter().filter(|key| key.0 == i) {
                reached = reached.and_then(|()| self.cache.get(key)?.value.reach(&mut todo));
            }
        }
        if reached.is_none() {
            return;
        }
        let gone = |i: Instance| i >= start && !kept.contains(&i);
        for i in (start..self.instances.len()).filter(|&i| gone(i)) {
            self.captures.remove(&i);
            self.datasets.remove(&i);
        }
        let mut rest = self.forced.split_off(forced);
        rest.retain(|key| {
            if gone(key.0) {
                self.cache.remove(key);
            }
            !gone(key.0)
        });
        self.forced.append(&mut rest);
        self.instances
            .truncate(kept.last().map_or(start, |last| last + 1));
    }

    // The same syntax node supplies all the bindings of one opening. Keep
    // its evidence with the value, including when this is the second demand.
    pub(super) fn opened_member(&mut self, env: &Env, id: BindingId) -> Result<Value> {
        let binding = self.program.binding(id);
        let node = &binding.statement;
        let key = (env.instance, node.text_range());
        let ns = if let Some(cached) = self.opened.get(&key) {
            self.evidence.include(&cached.evidence, self.strict)?;
            cached.value.clone()
        } else {
            let previous = std::mem::take(&mut self.evidence);
            let result = self.eval(env, &node.first_child().unwrap());
            let evidence = std::mem::replace(&mut self.evidence, previous);
            let value = result?;
            self.evidence.include(&evidence, self.strict)?;
            self.opened.insert(
                key,
                Cached {
                    value: value.clone(),
                    evidence,
                },
            );
            value
        };
        self.member(env, node, ns, binding.key())
    }

    fn check_key(&self, env: &Env, site: &Node, value: &Value, key: &str) -> Result<()> {
        let valid = match value {
            Value::Record(fields) => fields.contains_key(key),
            Value::Projection(_, allowed) => allowed.contains(key),
            Value::Vocabulary(_) => true,
            Value::Native(Native::Namespace(ns)) => {
                ebo_modules::standard::resolve(ns, key).is_some()
            }
            Value::Module(instance) => {
                let module = self.module_of(*instance);
                self.program
                    .public_id(module, key, self.module_of(env.instance), site)?
                    .is_some()
                    || self
                        .program
                        .module(module)
                        .source
                        .archive()
                        .is_some_and(|a| a.tensors().contains_key(key))
            }
            Value::ResourceRoot(instance, root) => self
                .program
                .module(self.module_of(*instance))
                .resources
                .contains_key(&format!("{root}::{key}")),
            Value::Single(one) => one.name == key,
            _ => {
                return Err(self.error(
                    env,
                    site,
                    "M007",
                    format!("cannot project {}", value.kind()),
                ));
            }
        };
        if !valid {
            return Err(self.error(
                env,
                site,
                "M003",
                format!("missing or private member {key}"),
            ));
        }
        Ok(())
    }
    pub(super) fn selector(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let mut kids = node.children();
        let mut base = self.eval(env, &kids.next().unwrap())?;
        if node.kind() == Kind::Projection {
            if let Value::Traversal(path) = &base {
                return self.project_path(env, node, path);
            }
            if node.children().skip(1).any(|n| {
                n.first_child().is_some()
                    || n.children_with_tokens().any(|t| t.kind() == Kind::Colon)
            }) {
                return Err(self.error(
                    env,
                    node,
                    "M007",
                    "nested or relative fields require a graph-bound projection",
                ));
            }
            let mut keys = BTreeSet::new();
            for label in labels(node) {
                self.check_key(env, node, &base, label.text())?;
                keys.insert(label.text().into());
            }
            if let Value::Record(mut map) = base {
                map.retain(|k, _| keys.contains(k));
                return Ok(Value::Record(map));
            }
            return Ok(Value::Projection(Rc::new(base), keys.into()));
        }
        if let Some(key) = kids.next() {
            let selector = self.eval(env, &key)?;
            return self.computed_selector(env, node, base, selector);
        }
        let path = node.last_token().unwrap();
        for part in path.text().split("::").skip(1) {
            base = self.member(env, node, base, part)?;
        }
        Ok(base)
    }
    pub(super) fn product_value(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let mut fields = BTreeMap::new();
        let mut ordered = Vec::new();
        let mut named = node.kind() == Kind::Record;
        for child in node.children() {
            let mut insert = |label: String, v| {
                if fields.insert(label.clone(), v).is_some() {
                    Err(format!("duplicate field {label}"))
                } else {
                    Ok(())
                }
            };
            match child.kind() {
                Kind::Spread => match self.eval(env, &child.first_child().unwrap())? {
                    Value::Record(values) => {
                        named = true;
                        for (k, v) in values {
                            insert(k, v).map_err(|e| self.error(env, &child, "T004", e))?
                        }
                    }
                    Value::Tuple(values) => ordered.extend(values),
                    v => {
                        return Err(self.error(
                            env,
                            &child,
                            "T004",
                            format!("expected a record or tuple to spread, got {}", v.kind()),
                        ));
                    }
                },
                Kind::NamedArgument => {
                    let label = child.first_token().unwrap().text().to_string();
                    let value = self.eval(env, &child.first_child().unwrap())?;
                    insert(label, value).map_err(|e| self.error(env, &child, "T004", e))?;
                }
                _ => ordered.push(self.eval(env, &child)?),
            }
            if named && !ordered.is_empty() {
                return Err(self.error(
                    env,
                    &child,
                    "T004",
                    "cannot mix positional and named fields",
                ));
            }
        }
        Ok(if named {
            Value::Record(fields.into())
        } else {
            Value::Tuple(ordered.into())
        })
    }

    pub(super) fn instantiate_resource(&mut self, instance: Instance) -> Value {
        let id = self.instances.len();
        self.instances.push(self.module_of(instance));
        if self.tape.is_some() {
            self.ad_frames.push(id);
        }
        if let Some(env) = self.captures.get(&instance).cloned() {
            self.captures.insert(id, env);
        }
        Value::Module(id)
    }
}
