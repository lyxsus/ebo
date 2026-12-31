use super::{Candidate, Engine, Env, Instance, Named, Value};
use ebo_core::Iri;
use ebo_modules::{BindingId, KindOfBinding, Result, Target};
use ebo_syntax::{Kind, Node, TextRange, find::find};
use oxrdf::NamedNode;
use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
    sync::Arc,
};

impl Engine<'_> {
    pub(super) fn force(&mut self, instance: Instance, id: BindingId) -> Result<Value> {
        use super::execution::{Kind, Phase, Work};

        let key = (instance, id);
        if let Some(entry) = self.cache.get(&key) {
            // A cache hit is a reuse, even when its producer preceded this
            // journal. Never start work or duplicate the cache lookup.
            let task = self.execution.as_ref().and_then(|context| {
                let binding = self.program.binding(id);
                let mut task = self.execution_task(Kind::Binding, binding.owner, &binding.statement)?;
                if let Some(&physical) = context.cached_work.get(&key) {
                    task.reuse(physical);
                }
                Some(task)
            });
            let result = self.evidence.include(&entry.evidence, self.strict).map(|()| entry.value.clone());
            if let Some(task) = task {
                let phase = if result.is_ok() { Phase::Reused } else { Phase::Failed };
                task.finish(phase, None, Work::Unknown);
            }
            return result;
        }
        if self.execution.is_some() {
            let binding = self.program.binding(id);
            if let Some(task) = self.begin_execution_task(Kind::Binding, binding.owner, &binding.statement) {
                let physical = task.id();
                let result = self.execute_started(task, |engine| engine.force_uncached(instance, id));
                if result.is_ok() && self.cache.contains_key(&key) {
                    self.execution.as_mut().unwrap().cached_work.insert(key, physical);
                }
                return result;
            }
        }
        self.force_uncached(instance, id)
    }

    fn force_uncached(&mut self, instance: Instance, id: BindingId) -> Result<Value> {
        let key = (instance, id);
        let b = self.program.binding(id);
        if let Some(start) = self.active.iter().position(|k| k == &key) {
            let mut problem = self.program.error(
                b.owner,
                &b.statement,
                "M006",
                format!("strict initialization cycle for {}", b.key()),
            );
            for &(_, dep) in &self.active[start..] {
                problem.notes.push(format!(
                    "{} at {}",
                    self.program.binding(dep).name.text(),
                    self.program.site(dep)
                ));
            }
            return Err(problem);
        }
        self.active.push(key);
        let parent = std::mem::take(&mut self.evidence);
        // A caller's request to trace must not change the cached definition.
        let demand = std::mem::take(&mut self.demand);
        // A module binding is closed over its own lexical scope. In
        // particular, a constant computed by gradient must not retain
        // an unrelated caller's arena in the cross-call cache. Keep the
        // effect guard (ad_depth) in force throughout initialization.
        let closed = self.program.module(b.owner).parent.is_none();
        let tape = if closed { self.tape.take() } else { None };
        let result = self.initialize(instance, id);
        if closed {
            self.tape = tape;
        }
        self.demand = demand;
        let evidence = std::mem::replace(&mut self.evidence, parent);
        self.active.pop();
        let value = result?.label(b.key());
        self.evidence.include(&evidence, self.strict)?;
        if self.suspended > 0 && matches!(value, Value::Residual(_) | Value::Partial(_)) {
            // A suspended definition may include an unevaluated error or read.
            // It must not replace an ordinary later demand for the binding.
            return Ok(value);
        }
        if self.open_blocks > 0 {
            self.forced.push(key);
        }
        self.cache.insert(
            key,
            super::Cached {
                value: value.clone(),
                evidence,
            },
        );
        Ok(value)
    }

    fn initialize(&mut self, instance: Instance, id: BindingId) -> Result<Value> {
        let b = self.program.binding(id);
        let env = Env {
            instance,
            ..Env::default()
        };
        let name = b.key();
        if let Some(t) = self
            .program
            .module(b.owner)
            .source
            .archive()
            .and_then(|a| a.tensors().get(name))
        {
            return Ok(Value::Dense(Box::new(t.clone())));
        }
        if self.program.alias_targets(id).is_some() {
            let leaves = self.program.terminals(id);
            if leaves.is_empty() {
                let mut problem = self.error(
                    &env,
                    &b.statement,
                    "M005",
                    format!("ungrounded alias {name}"),
                );
                let mut seen = BTreeSet::new();
                let mut next = vec![id];
                while let Some(here) = next.pop() {
                    if seen.insert(here) {
                        problem.notes.push(format!(
                            "{} at {}",
                            self.program.binding(here).name.text(),
                            self.program.site(here)
                        ));
                        next.extend(self.program.alias_targets(here).unwrap_or_default());
                    }
                }
                return Err(problem);
            }
            if self.program.module(b.owner).explicit() && leaves.len() > 1 {
                // Resolve before forcing any competing definition. Equality of
                // the returned values can never settle a namespace collision.
                self.program.declaration_target(id)?;
                let leaf = *leaves.first().unwrap();
                let owner = self.program.binding(leaf).owner;
                return self.force(if owner == b.owner { instance } else { owner }, leaf);
            }
            let mut candidates = Vec::new();
            for leaf in leaves {
                let owner = self.program.binding(leaf).owner;
                let value = self.force(if owner == b.owner { instance } else { owner }, leaf)?;
                add(&mut candidates, value, self.program.site(leaf));
            }
            return self.unique(&env, &b.statement, name, candidates);
        }
        match b.kind {
            KindOfBinding::Rdf => {
                let m = self.program.module(b.owner);
                Ok(Value::Iri(
                    m.vocabularies
                        .resolve(&b.statement)
                        .map_err(|d| m.source.diagnostic(d))?
                        .value,
                ))
            }
            KindOfBinding::Vocabulary => Ok(Value::Vocabulary(
                self.program
                    .module(b.owner)
                    .vocabulary(name)
                    .unwrap()
                    .clone(),
            )),
            KindOfBinding::Module(dep) => Ok(Value::Module(dep)),
            KindOfBinding::Function => Ok(Value::Function(instance, id)),
            KindOfBinding::Member => self.opened_member(&env, id),
            KindOfBinding::Selective(_) => unreachable!("selective import has a forwarding edge"),
            KindOfBinding::Value => {
                let mut value =
                    self.argument(&env, &b.body().unwrap(), &env, b.annotation().as_ref())?;
                if let Some(ann) = b.annotation() {
                    self.enforce(&env, &ann, &mut value, name)?;
                }
                Ok(value)
            }
        }
    }

    fn unique(
        &self,
        env: &Env,
        node: &Node,
        name: &str,
        mut choices: Vec<Candidate>,
    ) -> Result<Value> {
        match choices.len() {
            1 => Ok(choices.pop().unwrap().value),
            0 => Err(self.error(env, node, "M003", format!("missing export {name}"))),
            _ => {
                let mut err = self.error(env, node, "M004", format!("ambiguous export {name}. Qualify the name or select one declaration explicitly"));
                for choice in choices {
                    let label = match &choice.value {
                        Value::Iri(i) => i.to_string(),
                        v => v.kind().into(),
                    };
                    err.notes
                        .push(format!("{label} from {}", choice.origins.join(", ")));
                }
                Err(err)
            }
        }
    }

    pub(super) fn candidates(
        &mut self,
        env: &Env,
        node: &Node,
        namespace: &Value,
        name: &str,
    ) -> Result<Vec<Candidate>> {
        let mut out = Vec::new();
        let mut declarations: Vec<((Option<Instance>, Target), Candidate)> = Vec::new();
        let mut pending = vec![namespace];
        let mut ungrounded = None;
        while let Some(next) = pending.pop() {
            match next {
                f if name == "apply" && super::neural::callable(f) => {
                    add(&mut out, f.clone(), "ordinary function".into());
                }
                Value::Native(ebo_modules::standard::Native::Namespace(ns)) => {
                    if let Some(target) = ebo_modules::standard::resolve(ns, name) {
                        add(
                            &mut out,
                            Self::native_value(target),
                            format!("{ns}::{name}"),
                        );
                    }
                }
                Value::ResourceRoot(instance, root) => {
                    let m = self.program.module(self.module_of(*instance));
                    if let Some(dep) = m.resources.get(&format!("{root}::{name}")) {
                        add(&mut out, Value::Module(*dep), format!("{root}::{name}"));
                    }
                }
                Value::Projection(source, allowed) => {
                    if allowed.contains(name) {
                        pending.push(source);
                    }
                }
                Value::Type(ty) => {
                    if let crate::types::Type::Product(fields) = &**ty
                        && let Some(ty) = fields.get(name)
                    {
                        add(
                            &mut out,
                            Value::Type(ty.clone().into()),
                            format!("type field {name}"),
                        );
                    }
                }
                Value::Record(values) => {
                    if let Some(value) = values.get(name) {
                        add(&mut out, value.clone(), format!("field {name}"));
                    }
                }
                Value::Module(instance) => {
                    let module = self.module_of(*instance);
                    let m = self.program.module(module);
                    if let Some(t) = m.source.archive().and_then(|a| a.tensors().get(name)) {
                        add(
                            &mut out,
                            Value::Dense(Box::new(t.clone())),
                            format!("{}::{name}", m.source.location),
                        );
                        continue;
                    }
                    if m.explicit() {
                        let Some(id) = self.program.public_id(
                            module,
                            name,
                            self.module_of(env.instance),
                            node,
                        )?
                        else {
                            continue;
                        };
                        let via = if self.program.binding(id).owner == module {
                            *instance
                        } else {
                            self.program.binding(id).owner
                        };
                        // A legacy caller still merges equal RDF terms, even
                        // when the defining module has adopted explicit exports.
                        if !self.program.module(self.module_of(env.instance)).explicit() {
                            let value = self.force(via, id)?;
                            for origin in m.declarations(name) {
                                add(&mut out, value.clone(), self.program.site(origin));
                            }
                            continue;
                        }
                        // A re-export diamond shares a terminal declaration.
                        // A new instance has its own local declaration cells.
                        let target = self.program.declaration_target(id)?;
                        let local = match &target {
                            Target::Declaration(i) | Target::Term(i, _) | Target::Vocabulary(i) => {
                                self.program.binding(*i).owner == module
                            }
                            Target::Standard(_) => false,
                            _ => true,
                        };
                        let identity =
                            ((local && *instance != module).then_some(*instance), target);
                        let origins = m.declarations(name).map(|i| self.program.site(i));
                        if let Some((_, prior)) = declarations
                            .iter_mut()
                            .find(|(other, _)| other == &identity)
                        {
                            prior.origins.extend(origins);
                        } else {
                            let value = self.force(via, id)?;
                            declarations.push((
                                identity,
                                Candidate {
                                    value,
                                    origins: origins.collect(),
                                },
                            ));
                        }
                        continue;
                    }
                    for id in m.declarations(name) {
                        let leaves = self.program.terminals(id);
                        if leaves.is_empty() {
                            ungrounded = Some((*instance, id));
                        }
                        for leaf in leaves {
                            let owner = self.program.binding(leaf).owner;
                            let via = if owner == module { *instance } else { owner };
                            let value = self.force(via, leaf)?;
                            let mut origin = self.program.site(id);
                            if id != leaf {
                                origin.push_str(&format!(" -> {}", self.program.site(leaf)));
                            }
                            add(&mut out, value.label(name), origin);
                        }
                    }
                }
                Value::Namespace(values) => pending.extend(values.iter().rev()),
                Value::Single(one) => {
                    let Named {
                        name: key,
                        value,
                        origin,
                    } = &**one;
                    if name == key {
                        add(&mut out, value.as_ref().clone(), origin.clone());
                    }
                }
                Value::Quantized(q) => {
                    if let Some(v) = q
                        .member(name)
                        .map_err(|e| self.error(env, node, "N005", e))?
                    {
                        add(&mut out, v, "quantized weight".into());
                    }
                }
                Value::Optimizer(s) => {
                    if let Some(v) = s
                        .member(name)
                        .map_err(|e| self.error(env, node, "N004", e))?
                    {
                        add(&mut out, v, "optimizer".into());
                    }
                }
                Value::Stream(stream) => {
                    let child = stream
                        .substream(&Value::String(name.into()))
                        .map_err(|e| self.error(env, node, "O002", e))?;
                    add(&mut out, Value::Stream(Box::new(child)), stream.id());
                }
                Value::Vocabulary(base) => {
                    let iri = self.term(env, node, base, name)?;
                    add(&mut out, Value::Iri(iri), base.to_string());
                }
                v => {
                    return Err(self.error(
                        env,
                        node,
                        "M007",
                        format!("{} has no namespace members", v.kind()),
                    ));
                }
            }
        }
        for (_, mut declaration) in declarations {
            declaration.origins.sort();
            declaration.origins.dedup();
            out.push(declaration);
        }
        if out.is_empty()
            && let Some((via, id)) = ungrounded
        {
            // Emit the alias trace only when nothing grounded the name.
            self.force(via, id)?;
        }
        Ok(out)
    }

    pub(super) fn member(
        &mut self,
        env: &Env,
        node: &Node,
        namespace: Value,
        name: &str,
    ) -> Result<Value> {
        if let Value::Traversal(path) = &namespace {
            return self.path_member(env, node, path, name, None);
        }
        if let Value::Question(path) = &namespace
            && path.path().is_some()
        {
            return self.symbolic_member(env, node, path, name, None);
        }
        if let Value::Vocabulary(base) = &namespace {
            return self.term(env, node, base, name).map(Value::Iri);
        }
        let choices = self.candidates(env, node, &namespace, name)?;
        // Not an export: a field that a record has no value for.
        if choices.is_empty()
            && let Value::Record(fields) = &namespace
        {
            let has: Vec<_> = fields.into_iter().map(|(k, _)| k.as_str()).collect();
            let message = format!(
                "missing field {name}: the record has {}",
                if has.is_empty() {
                    "no fields".into()
                } else {
                    has.join(", ")
                }
            );
            return Err(self.error(env, node, "M003", message));
        }
        let mut result = self.unique(env, node, name, choices);
        if let Err(e) = &mut result
            && e.code == "M003"
        {
            let mut pending = vec![&namespace];
            while let Some(ns) = pending.pop() {
                match ns {
                    Value::Module(i) => {
                        let module = self.program.module(self.module_of(*i));
                        e.notes.push(format!(
                            "module {} exports {}",
                            module.source.location,
                            module.exports().take(6).collect::<Vec<_>>().join(", ")
                        ));
                    }
                    Value::Namespace(parts) => pending.extend(parts.iter().rev()),
                    Value::Single(one) => e
                        .notes
                        .push(format!("exports {} at {}", one.name, one.origin)),
                    _ => (),
                }
            }
        }
        result
    }

    /// The term that a vocabulary makes of a name.
    fn term(&self, env: &Env, node: &Node, base: &NamedNode, name: &str) -> Result<Iri> {
        let text = [base.as_str(), name].concat();
        // Letters after a whole path segment or `#` keep an IRI valid.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        if base.as_str().ends_with(['/', '#']) && name.bytes().all(plain) {
            return Ok(Arc::new(NamedNode::new_unchecked(text)));
        }
        let iri = NamedNode::new(text)
            .map_err(|e| self.error(env, node, "R002", format!("invalid vocabulary IRI ({e})")))?;
        Ok(Arc::new(iri))
    }

    /// The vocabulary that a prefix names wherever it stands in one graph.
    /// Nothing means that each name has to go through `reference`.
    pub(super) fn prefix(&mut self, env: &Env, base: &str) -> Result<Option<Iri>> {
        let m = self.program.module(self.module_of(env.instance));
        if base.is_empty() {
            return Ok(m.vocabulary("").cloned());
        }
        let root = |key: &String| key.split("::").next() == Some(base);
        if base.starts_with(['$', '<'])
            || env.locals.get(base).is_some()
            || m.resources.keys().any(root)
        {
            return Ok(None);
        }
        let Some(&id) = m.locals.get(base) else {
            return Ok(None);
        };
        Ok(match self.force(env.instance, id)? {
            Value::Vocabulary(iri) => Some(iri),
            _ => None,
        })
    }

    /// The terms of all names in the statements of a graph, in their order.
    pub(super) fn terms(&mut self, env: &Env, graph: &Node) -> Result<Vec<(TextRange, Iri)>> {
        let mut prefixes = HashMap::<String, Option<Iri>>::new();
        let mut terms = vec![];
        for statement in graph
            .children()
            .filter(|n| matches!(n.kind(), Kind::Fact | Kind::NamedGraph))
        {
            for name in find(&statement, |n| n.kind() == Kind::Reference, |_| true) {
                let token = name.first_token().unwrap();
                if token.kind() == Kind::Blank {
                    continue;
                }
                let mut term = None;
                if token.kind() == Kind::Path
                    && let Some((base, last)) = token.text().split_once("::")
                    && !last.is_empty()
                    && !last.contains("::")
                {
                    if !prefixes.contains_key(base) {
                        let vocabulary = self.prefix(env, base)?;
                        prefixes.insert(base.into(), vocabulary);
                    }
                    if let Some(vocabulary) = &prefixes[base] {
                        term = Some(self.term(env, &name, vocabulary, last)?);
                    }
                }
                let term = match term {
                    Some(term) => term,
                    None => self.rdf(env, &name)?,
                };
                terms.push((name.text_range(), term));
            }
        }
        Ok(terms)
    }

    /// First segment follows lexical scope. Later segments always select
    /// members. Only a concrete vocabulary can generate a new IRI.
    pub(super) fn reference(
        &mut self,
        env: &Env,
        node: &Node,
        text: &str,
        rdf: bool,
    ) -> Result<Value> {
        let m = self.program.module(self.module_of(env.instance));
        if let Some(iri) = text.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
            return NamedNode::new(iri)
                .map(|i| Value::Iri(Arc::new(i)))
                .map_err(|e| self.error(env, node, "R002", format!("invalid IRI ({e})")));
        }
        let default = || {
            m.vocabulary("")
                .cloned()
                .map(Value::Vocabulary)
                .ok_or_else(|| {
                    m.source.error(
                        "R002",
                        node.text_range(),
                        format!("no default vocabulary declared for {text}"),
                    )
                })
        };
        if text == "::" {
            return default();
        }
        let mut parts = text.split("::").peekable();
        let base = parts.next().unwrap();
        let capture = base.starts_with('$');
        let name = base.strip_prefix('$').unwrap_or(base);
        let local = env.locals.get(name).cloned();
        if !capture
            && parts.peek().is_none()
            && let Some(iri) = m.vocabulary_alias(name)
        {
            if local.is_some() || m.locals.contains_key(name) || m.opens.contains_key(name) {
                return Err(self.error(
                    env,
                    node,
                    "R002",
                    format!("lexical binding {name} conflicts with a named RDF import"),
                ));
            }
            return Ok(Value::Iri(iri.clone()));
        }
        if rdf && !capture && m.explicit() && parts.peek().is_none() {
            return self.member(env, node, default()?, name);
        }
        if m.explicit()
            && !capture
            && !base.is_empty()
            && local.is_none()
            && let Some((key, &dep)) = m
                .resources
                .iter()
                .filter(|(key, _)| {
                    text == key.as_str()
                        || text
                            .strip_prefix(key.as_str())
                            .is_some_and(|s| s.starts_with("::"))
                })
                .max_by_key(|(key, _)| key.len())
        {
            let mut value = Value::Module(dep);
            for part in text[key.len()..].split("::").skip(1) {
                value = self.member(env, node, value, part)?;
            }
            return Ok(value);
        }
        let binding = m.locals.get(name).copied();
        if rdf && !capture && parts.peek().is_none() && (local.is_some() || binding.is_some()) {
            return Err(self.error(env,node,"R002",format!("{name} is a lexical binding. Use ::{name} for an RDF name or ${name} for a capture")));
        }
        let mut v = if base.is_empty() {
            default()?
        } else if let Some(v) = local {
            v
        } else if let Some(id) = binding {
            self.force(env.instance, id)?
        } else if m.explicit()
            && let Some(v) = self.lexical_value(env, node, name)?
        {
            v
        } else if !rdf
            && env.instance == 0
            && let Some(input) = self.inputs.get(name)
        {
            input.clone()
        } else if !rdf
            && !m.explicit()
            && !m.declared_default
            && let Some(unary) = super::Unary::named(text)
        {
            Value::Unary(unary)
        } else if !rdf && !m.explicit() && text == "i" && !m.declared_default {
            Value::Exact(Box::new(crate::exact::Atom::Imaginary(
                crate::exact::integer(1),
            )))
        } else if !rdf
            && !m.explicit()
            && !capture
            && parts.peek().is_none()
            && !m.declared_default
            && let Some(d) = crate::exact::Domain::named(name)
        {
            Value::Exact(Box::new(crate::exact::Atom::Domain(d)))
        } else if !rdf
            && m.explicit()
            && !capture
            && parts.peek().is_none()
            && !m
                .declarations(name)
                .any(|id| self.program.binding(id).kind == ebo_modules::KindOfBinding::Rdf)
        {
            // An RDF term is spelled ::name in an expression. A bare name that
            // no scope binds is a mistake even when it would make a valid IRI.
            let owner = self.module_of(env.instance);
            let message = self.program.unknown_name(owner, node, name);
            return Err(self.error(env, node, "M003", message));
        } else if capture {
            return Err(self.error(env, node, "R002", format!("unbound capture {base}")));
        } else if parts.peek().is_some() {
            return Err(self.error(env, node, "M003", format!("unknown namespace {base}")));
        } else {
            self.member(env, node, default()?, name)?
        };
        for part in parts {
            v = self.member(env, node, v, part)?;
        }
        Ok(v)
    }

    pub(super) fn rdf(&mut self, env: &Env, node: &Node) -> Result<Iri> {
        if node.kind() != Kind::Reference {
            return Err(self.error(env, node, "R002", "expected a fixed RDF name or capture"));
        }
        let token = node.first_token().unwrap();
        if !matches!(
            token.kind(),
            Kind::Name | Kind::Iri | Kind::Path | Kind::Capture
        ) {
            return Err(self.error(env, node, "R002", "expected a fixed RDF name or capture"));
        }
        match self.reference(env, node, token.text(), true)? {
            Value::Iri(i) => Ok(i),
            other => Err(self.error(
                env,
                node,
                "R002",
                format!("expected an RDF IRI, got {}", other.kind()),
            )),
        }
    }
}

fn add(choices: &mut Vec<Candidate>, value: Value, origin: String) {
    if let Some(found) = choices.iter_mut().find(|v| same(&v.value, &value)) {
        if !found.origins.contains(&origin) {
            found.origins.push(origin);
        }
    } else {
        choices.push(Candidate {
            value,
            origins: vec![origin],
        });
    }
}

pub(super) fn same(a: &Value, b: &Value) -> bool {
    super::stack::roomy(|| same_parts(a, b))
}

fn same_parts(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Iri(a), Value::Iri(b)) | (Value::Vocabulary(a), Value::Vocabulary(b)) => a == b,
        (Value::Term(a), Value::Term(b)) => a == b,
        (Value::Term(a), v) | (v, Value::Term(a)) => v.as_ground().as_ref() == Some(a),
        (Value::Map(a), Value::Map(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|other| same(v, other)))
        }
        (Value::Question(a), Value::Question(b)) if a.same(b) => true,
        // Real values of this kind could be equal. Fail the replay later
        // instead of choosing a branch the program would not take.
        (Value::Question(q), v) | (v, Value::Question(q)) => {
            if q.kind() == v.kind() {
                crate::logic::replay::UNDECIDED.set(true);
            }
            false
        }
        (Value::Bytes(a), Value::Bytes(b)) => a == b,
        (Value::LookupTable(a), Value::LookupTable(b)) => Rc::ptr_eq(a, b),
        (Value::Dense(a), Value::Dense(b)) => a == b,
        (Value::Quantized(a), Value::Quantized(b)) => Rc::ptr_eq(a, b),
        (Value::Optimizer(a), Value::Optimizer(b)) => Rc::ptr_eq(a, b),
        (Value::Stream(a), Value::Stream(b)) => a == b,
        (Value::Labeled(a), Value::Labeled(b)) => {
            a.axes() == b.axes()
                && a.positional()
                    .is_ok_and(|v| b.positional().is_ok_and(|w| v == w))
        }
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Exact(a), Value::Exact(b)) => a == b,
        (Value::Residual(a), Value::Residual(b)) => a.id() == b.id(),
        (Value::Partial(a), Value::Partial(b)) => Rc::ptr_eq(a, b),
        (Value::Remembered(a), Value::Remembered(b)) => Rc::ptr_eq(a, b),
        (Value::Claim(a), Value::Claim(b)) => Rc::ptr_eq(a, b),
        (Value::Solution(a), Value::Solution(b)) => Rc::ptr_eq(a, b),
        (Value::Fixed(a), Value::Fixed(b)) => Rc::ptr_eq(a, b),
        (Value::Integer(a), Value::Integer(b)) => a == b,
        (Value::Linear(p, a), Value::Linear(q, b)) => p == q && a == b,
        (Value::Float(a), Value::Float(b)) => a == b,
        (Value::Frame(a), Value::Frame(b)) => {
            Rc::ptr_eq(a, b)
                || (a.header() == b.header()
                    && a.values()
                        .iter()
                        .zip(b.values())
                        .all(|(l, r)| l.to_bits() == r.to_bits()))
        }
        (Value::Backward(a), Value::Backward(b)) => Rc::ptr_eq(a, b),
        (Value::Compiled(a), Value::Compiled(b)) => Rc::ptr_eq(a, b),
        (Value::Gradient(a), Value::Gradient(b)) | (Value::Jacobian(a), Value::Jacobian(b)) => {
            Rc::ptr_eq(a, b)
        }
        (Value::TrainingCheck(a), Value::TrainingCheck(b)) => Rc::ptr_eq(a, b),
        (Value::Unary(a), Value::Unary(b)) => a == b,
        (Value::Distribution(a), Value::Distribution(b)) => Rc::ptr_eq(a, b),
        (Value::Shard(a), Value::Shard(b)) => a == b,
        (Value::Placement(a), Value::Placement(b)) => Rc::ptr_eq(a, b),
        (Value::DotCheck(a), Value::DotCheck(b)) => Rc::ptr_eq(a, b),
        (Value::Axis(a), Value::Axis(b)) => a == b,
        (Value::Keyed(a), Value::Keyed(b)) => a == b,
        (Value::Tensor(a), Value::Tensor(b)) => a.equivalent(b),
        (Value::Module(a), Value::Module(b)) => a == b,
        (Value::Function(a, x), Value::Function(b, y)) => a == b && x == y,
        (Value::Graph(a), Value::Graph(b)) => Rc::ptr_eq(a, b),
        (Value::Cards(a), Value::Cards(b)) => Rc::ptr_eq(a, b),
        (Value::Selection(a, k), Value::Selection(b, l)) => Rc::ptr_eq(a, b) && k == l,
        (Value::Interaction(a), Value::Interaction(b)) => a == b,
        (Value::Rows(a), Value::Rows(b)) => Rc::ptr_eq(a, b),
        (Value::Validation(a), Value::Validation(b)) => Rc::ptr_eq(a, b),
        (Value::Type(a), Value::Type(b)) => a == b,
        (Value::Check(a), Value::Check(b)) => Rc::ptr_eq(a, b),
        (Value::Pattern(a), Value::Pattern(b)) => Rc::ptr_eq(&a.op, &b.op),
        (Value::Snapshot(a), Value::Snapshot(b)) => Rc::ptr_eq(a, b),
        (Value::Native(a), Value::Native(b)) => a == b,
        (Value::Record(a), Value::Record(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|other| same(v, other)))
        }
        (Value::Tuple(a), Value::Tuple(b)) | (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
        }
        _ => false,
    }
}
