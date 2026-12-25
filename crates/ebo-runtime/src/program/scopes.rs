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
        // A tape releases its own blocks after it has read their numbers.
        // Schemas remain conservatively retained if this block made one.
        // A Problem contains diagnostic text, not an escaping runtime value.
        if self.tape.is_none() && self.schemas.len() == schemas {
            let mut todo = Vec::new();
            let reached = match &value {
                Ok(value) => reach(value, &mut todo),
                Err(_) => Some(()),
            };
            let openings_changed = self.opened.len() != opened;
            self.finish_block(instance, forced, openings_changed, todo, reached);
        }
        if self.open_blocks == 0 {
            self.forced.clear();
        }
        value
    }

    /// Forget the instances made since `start` that neither the block's
    /// value nor an outer binding/opening forced meanwhile can still reach.
    fn finish_block(
        &mut self,
        start: Instance,
        forced: usize,
        openings_changed: bool,
        mut todo: Vec<Instance>,
        mut reached: super::values::Reach,
    ) {
        for key in self.forced[forced..].iter().filter(|key| key.0 < start) {
            reached = reached.and_then(|()| self.cache.get(key)?.value.reach(&mut todo));
        }
        // Opening values can hold modules/functions even when the demanded
        // member was a scalar. Old owner entries are roots; a locally owned
        // opening is reachable only if its owner is reachable.
        if openings_changed {
            for ((owner, _), cached) in &self.opened {
                if *owner < start {
                    reached = reached.and_then(|()| cached.value.reach(&mut todo));
                }
            }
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
            if openings_changed {
                for ((owner, _), cached) in &self.opened {
                    if *owner == i {
                        reached = reached.and_then(|()| cached.value.reach(&mut todo));
                    }
                }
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
        if openings_changed {
            self.opened.retain(|(owner, _), _| !gone(*owner));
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

#[cfg(test)]
mod lifetime_diagnostics {
    use super::*;
    use ebo_modules::{Program, Source};
    use serde_json::json;

    /// The engine initializes one slot per static program module. Dynamic
    /// slots above this boundary may be retained or merely high-water holes.
    /// Map-owned IDs describe stored entries, not a proof of reachability.
    fn snapshot(engine: &Engine<'_>, fixture: &str, phase: &str, step: usize) {
        let static_slots = engine.program.modules().len();
        let slots = engine.instances.len();
        let mut owned = BTreeSet::new();
        let mut counts = |ids: Vec<Instance>| {
            let mut static_count = 0;
            let mut dynamic_count = 0;
            let mut invalid_count = 0;
            for instance in ids {
                if instance >= slots {
                    invalid_count += 1;
                } else if instance < static_slots {
                    static_count += 1;
                } else {
                    dynamic_count += 1;
                    owned.insert(instance);
                }
            }
            json!({"static":static_count, "dynamic":dynamic_count, "invalid":invalid_count})
        };
        let cache = counts(engine.cache.keys().map(|key| key.0).collect());
        let opened = counts(engine.opened.keys().map(|key| key.0).collect());
        let captures = counts(engine.captures.keys().copied().collect());
        let datasets = counts(engine.datasets.keys().copied().collect());
        // Observe only the direct instance references in these simple test
        // fixtures. Do not call Value::reach here: that walk can populate
        // interior plain-value caches and change the measured execution.
        let mut direct_roots = BTreeSet::new();
        let static_values = engine
            .cache
            .iter()
            .filter(|(key, _)| key.0 < static_slots)
            .map(|(_, cached)| &cached.value)
            .chain(
                engine
                    .opened
                    .iter()
                    .filter(|(key, _)| key.0 < static_slots)
                    .map(|(_, cached)| &cached.value),
            );
        for value in static_values {
            if let Value::Function(instance, _)
            | Value::Module(instance)
            | Value::ResourceRoot(instance, _) = value
                && *instance >= static_slots
                && *instance < slots
            {
                direct_roots.insert(*instance);
            }
        }
        let mut capture_parents = BTreeSet::new();
        for instance in &direct_roots {
            let mut next = *instance;
            while next >= static_slots && next < slots && capture_parents.insert(next) {
                let Some(outer) = engine.captures.get(&next) else {
                    break;
                };
                next = outer.instance;
            }
        }
        let row = json!({
            "fixture":fixture,"phase":phase,"step":step,
            "staticSlots":static_slots,"dynamicSlots":slots.saturating_sub(static_slots),
            "instanceVectorCapacity":engine.instances.capacity(),
            "mapOwnedDynamicInstances":owned.len(),
            "dynamicSlotsWithoutOwnerMap":slots.saturating_sub(static_slots).saturating_sub(owned.len()),
            "cache":cache,"opened":opened,"captures":captures,"datasets":datasets,
            "directStaticRootedDynamicIDs":direct_roots,
            "directStaticRootedCaptureChainIDs":capture_parents,
            "schemas":engine.schemas.len(),
            "forced":engine.forced.len(),"active":engine.active.len(),"openBlocks":engine.open_blocks,
            "mapCapacity":{"cache":engine.cache.capacity(),"opened":engine.opened.capacity(),
                           "captures":engine.captures.capacity(),"datasets":engine.datasets.capacity()},
        });
        println!("LIFETIME_DIAGNOSTIC {row}");
        // Settled execution should not leave an active evaluation stack.
        // Retention counts are observations, not pass/fail requirements.
        assert_eq!(engine.open_blocks, 0);
        assert!(engine.active.is_empty());
        assert!(engine.forced.is_empty());
        assert!(engine.instances.len() >= static_slots);
    }

    fn owner_signature(engine: &Engine<'_>) -> (usize, usize, usize, usize, usize) {
        let boundary = engine.program.modules().len();
        let slots = engine.instances.len();
        let mut owners = BTreeSet::new();
        let mut count = |ids: Vec<Instance>| {
            ids.into_iter()
                .filter(|&id| {
                    assert!(id < slots, "invalid owner instance {id}");
                    if id >= boundary {
                        owners.insert(id);
                        true
                    } else {
                        false
                    }
                })
                .count()
        };
        let cache = count(engine.cache.keys().map(|key| key.0).collect());
        let opened = count(engine.opened.keys().map(|key| key.0).collect());
        let captures = count(engine.captures.keys().copied().collect());
        let datasets = count(engine.datasets.keys().copied().collect());
        (owners.len(), cache, opened, captures, datasets)
    }

    fn integer(value: Value) -> i64 {
        match value {
            Value::Integer(value) => value,
            other => panic!("expected integer, got {}", other.kind()),
        }
    }

    fn call_integer(engine: &mut Engine<'_>, name: &str, seed: i64, expected: i64) {
        let value = engine.skill_call(name, vec![Value::Integer(seed)]).unwrap();
        assert_eq!(integer(value), expected, "{name} at seed {seed}");
    }

    fn fail(engine: &mut Engine<'_>, seed: i64) {
        let error = engine
            .skill_call("fail", vec![Value::Integer(seed)])
            .err()
            .expect("deliberate failure");
        assert!(
            error.message.contains("expected deliberate failure"),
            "{}",
            error.message
        );
    }

    fn run_fixture(
        source: &str,
        label: &str,
        prewarm: impl Fn(&mut Engine<'_>),
        success: impl Fn(&mut Engine<'_>, i64),
    ) {
        let program = Program::link(Source::new("lifetime-diagnostic.ebo", source), |_, _| {
            Err("no imports".into())
        })
        .unwrap();
        for warm in [false, true] {
            let mut deny = |_: &str, _: &str| Err("no reads".into());
            let mut engine = Engine::new(&program, &mut deny);
            engine.prepare_skill().unwrap();
            let fixture = format!("{label}-{}", if warm { "prewarm" } else { "cold" });
            snapshot(&engine, &fixture, "prepared", 0);
            if warm {
                prewarm(&mut engine);
                snapshot(&engine, &fixture, "prewarmed", 0);
            }
            let expected_owners = 0;
            let mut stable = warm.then(|| owner_signature(&engine));
            if let Some(signature) = stable {
                assert_eq!(
                    signature.0, expected_owners,
                    "{fixture} prewarm owner count"
                );
            }
            for seed in 1..=16 {
                fail(&mut engine, seed);
                if matches!(seed, 1 | 2 | 4 | 8 | 16) {
                    snapshot(&engine, &fixture, "post-failure", seed as usize);
                }
                let failed = owner_signature(&engine);
                assert_eq!(failed.0, expected_owners, "{fixture} failed at {seed}");
                if let Some(signature) = stable {
                    assert_eq!(
                        failed, signature,
                        "{fixture} failed dynamic growth at {seed}"
                    );
                } else {
                    stable = Some(failed);
                }
                success(&mut engine, seed);
                assert_eq!(
                    owner_signature(&engine),
                    stable.unwrap(),
                    "{fixture} success dynamic growth at {seed}"
                );
                if matches!(seed, 1 | 2 | 4 | 8 | 16) {
                    snapshot(&engine, &fixture, "post-success", seed as usize);
                }
            }
        }
    }

    #[test]
    fn tensor_block_failures_cold_and_prewarmed() {
        let source = r#"
            ...std::prelude.
            ...std::nn::prelude.
            transient(seed) = {
                numbers = [seed + index for index in arange(256)].
                temporaryTensor = tensor("Int64", numbers).
                sum(toList(temporaryTensor))
            }.
            pub fail(seed) = {
                temporary = transient(seed).
                require(temporary < 0, temporary, message: "expected deliberate failure")
            }.
            pub good(seed) = {
                temporary = transient(seed).
                temporary + 1
            }.
            pub warm(seed) = require(true, seed).
        "#;
        run_fixture(
            source,
            "tensor",
            |engine| {
                call_integer(engine, "warm", 0, 0);
                call_integer(engine, "good", 0, 32641);
            },
            |engine, seed| call_integer(engine, "good", seed, 256 * seed + 32641),
        );
    }

    #[test]
    fn shared_closure_and_successful_escapes_cold_and_prewarmed() {
        let source = r#"
            ...std::prelude.
            shared = { base = 73. add(extra) = base + extra. add }.
            pub fail(seed) = {
                localTotal = shared(seed).
                require(localTotal < 0, localTotal, message: "expected deliberate failure")
            }.
            pub recover(seed) = shared(seed).
            closure(seed) = {
                base = seed * 13.
                add(extra) = base + extra.
                add
            }.
            pub escape(seed) = {
                first = closure(seed).
                second = closure(seed + 1).
                first(2) + second(3)
            }.
            pub warm(seed) = require(true, seed).
        "#;
        let success = |engine: &mut Engine<'_>, seed| {
            call_integer(engine, "recover", seed, 73 + seed);
            call_integer(engine, "escape", seed, 26 * seed + 18);
        };
        run_fixture(
            source,
            "closure",
            |engine| {
                call_integer(engine, "warm", 0, 0);
                success(engine, 0);
            },
            success,
        );
    }

    #[test]
    fn local_dataset_and_opening_cold_and_prewarmed() {
        let source = r#"
            ...std::prelude.
            localSize(seed) = {
                ...std::rdf::prelude.
                localResource = { :: = <urn:local:>. item: Kind. }.
                observed = count(dataset(localResource)).
                observed + seed
            }.
            pub fail(seed) = {
                temporary = localSize(seed).
                require(temporary < 0, temporary, message: "expected deliberate failure")
            }.
            pub good(seed) = localSize(seed).
            pub warm(seed) = require(true, seed).
        "#;
        run_fixture(
            source,
            "local-dataset",
            |engine| {
                call_integer(engine, "warm", 0, 0);
                call_integer(engine, "good", 0, 1);
            },
            |engine, seed| call_integer(engine, "good", seed, seed + 1),
        );
    }
    #[test]
    fn outer_opened_module_is_rooted_even_when_first_member_is_scalar() {
        let source = r#"
            ...std::prelude.
            ...{ pub exposed = 42. pub other = 43. }.
            pub fail(seed) = {
                temporary = exposed + seed.
                require(temporary < 0, temporary, message: "expected deliberate failure")
            }.
            pub recover(seed) = other + seed.
        "#;
        let program = Program::link(Source::new("outer-opening.ebo", source), |_, _| {
            Err("no imports".into())
        })
        .unwrap();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        fail(&mut engine, 0);
        snapshot(&engine, "outer-opening", "first-failure", 0);
        assert_eq!(owner_signature(&engine).0, 1);
        assert!(engine.opened.iter().any(|((owner, _), cached)| *owner == 0
            && matches!(&cached.value, Value::Module(id) if *id>=engine.program.modules().len())));
        call_integer(&mut engine, "recover", 0, 43);
        let stable = owner_signature(&engine);
        for seed in 1..=16 {
            fail(&mut engine, seed);
            call_integer(&mut engine, "recover", seed, 43 + seed);
            assert_eq!(owner_signature(&engine), stable);
        }
        snapshot(&engine, "outer-opening", "post-recovery", 16);
    }

    #[test]
    fn returned_module_function_and_dataset_aliases_survive_failures() {
        let source = r#"
            ...std::prelude.
            ...std::rdf::prelude.
            pub makeClosure(seed) = { base = seed * 2. f(extra) = base + extra. f }.
            pub makeModule(seed) = {
                localResource = { :: = <urn:local:>. item: Kind. pub sample(extra) = seed + extra. }.
                localResource
            }.
            pub useClosure(f, extra) = f(extra).
            pub useModule(holder, extra) = holder::sample(extra) + count(dataset(holder)).
            pub copyGraph(holder) = dataset(holder).
            pub useGraph(data) = count(data).
            pub fail(seed) = {
                temporary = seed + 1.
                require(temporary < 0, temporary, message: "expected deliberate failure")
            }.
        "#;
        let program = Program::link(Source::new("returned-aliases.ebo", source), |_, _| {
            Err("no imports".into())
        })
        .unwrap();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        let closure = engine
            .skill_call("makeClosure", vec![Value::Integer(7)])
            .unwrap();
        let holder = engine
            .skill_call("makeModule", vec![Value::Integer(11)])
            .unwrap();
        let graph = engine
            .skill_call("copyGraph", vec![holder.clone()])
            .unwrap();
        let check = |engine: &mut Engine<'_>, extra: i64| {
            assert_eq!(
                integer(
                    engine
                        .skill_call("useClosure", vec![closure.clone(), Value::Integer(extra)])
                        .unwrap()
                ),
                14 + extra
            );
            assert_eq!(
                integer(
                    engine
                        .skill_call("useModule", vec![holder.clone(), Value::Integer(extra)])
                        .unwrap()
                ),
                12 + extra
            );
            assert_eq!(
                integer(engine.skill_call("useGraph", vec![graph.clone()]).unwrap()),
                1
            );
        };
        check(&mut engine, 0);
        let stable = owner_signature(&engine);
        assert!(
            stable.0 > 0 && stable.4 > 0,
            "returned resource and dataset retain their reachable owners"
        );
        for seed in 1..=16 {
            fail(&mut engine, seed);
            check(&mut engine, seed);
            assert_eq!(owner_signature(&engine), stable);
        }
        snapshot(&engine, "returned-aliases", "post-recovery", 16);
    }

    #[test]
    fn callback_error_after_evaluation_releases_temporary_scope() {
        let source = "...std::prelude. pub anchor = { temporary = 41. temporary + 1 }.";
        let program = Program::link(Source::new("callback-error.ebo", source), |_, _| {
            Err("no imports".into())
        })
        .unwrap();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        let block = program
            .module(0)
            .parse
            .root()
            .descendants()
            .find(|node| node.kind() == Kind::Block)
            .unwrap();
        let result: Result<Value> = engine.block_with(
            &Env::default(),
            &block,
            |engine, frame, result| {
                let actual = engine.eval(frame, result)?;
                assert_eq!(integer(actual), 42);
                Err(ebo_modules::Problem {
                    code: "CANCEL",
                    site: "synthetic callback".into(),
                    message: "synthetic cancellation error".into(),
                    notes: vec![],
                    span: None,
                })
            },
            Value::reach,
        );
        assert_eq!(result.err().unwrap().code, "CANCEL");
        assert_eq!(owner_signature(&engine), (0, 0, 0, 0, 0));
        snapshot(&engine, "callback-error", "post-error", 1);
    }
}
