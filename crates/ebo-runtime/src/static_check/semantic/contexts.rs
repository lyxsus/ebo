//! Context-sensitive specialization of latent effects. A closed invocation
//! has its own environment, even if the same function is passed elsewhere.
//! Unknown inputs, unsupported operations and exhausted budgets keep their
//! original conservative summaries. Only the edges of completed proofs replace
//! generic invocation edges. The Ebo propagation rules evaluate both graphs.
use super::{
    Constraints, HashMap, Index, Kind, NamedNode, Program, Term, Triple, child,
    contracts::{self, Contract},
    e, edge,
};
use oxrdf::NamedOrBlankNode;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

type Env = Rc<BTreeMap<usize, Argument>>;
type BoundFrame = (usize, Env, Vec<(usize, usize)>);
#[derive(Clone)]
struct Argument {
    label: Option<String>,
    source: usize,
    value: Value,
}
#[derive(Clone, Default)]
enum Value {
    #[default]
    Unknown,
    Function(usize, Env),
    Native(usize),
    Namespace(&'static str),
    Merged(Rc<Vec<Argument>>),
    Single,
    Method(usize, &'static str),
    Module(usize, Env),
    Record(Rc<BTreeMap<String, Argument>>),
    List(Rc<Vec<Argument>>),
    Tuple(Rc<Vec<Argument>>),
    Distribution(Rc<Vec<Argument>>),
    Deferred(usize, Rc<Argument>),
    LocalGraph,
    Iri,
    Text(String),
    Boolean(bool),
    Position(usize),
}

struct Invocation {
    site: usize,
    target: usize,
    method: Option<&'static str>,
    arguments: Vec<(usize, usize)>,
    depends: BTreeSet<usize>,
    children: Vec<Invocation>,
    origins: BTreeSet<usize>,
    selected: BTreeSet<usize>,
}
impl Invocation {
    fn new(site: usize, target: usize) -> Self {
        Self {
            site,
            target,
            method: None,
            arguments: vec![],
            depends: BTreeSet::new(),
            children: vec![],
            origins: BTreeSet::new(),
            selected: BTreeSet::new(),
        }
    }
}

pub(super) struct Sources<'a> {
    pub(super) target: &'a [Option<usize>],
    pub(super) native: &'a HashMap<usize, (String, NamedNode)>,
    pub(super) functions: &'a HashMap<usize, Vec<usize>>,
    pub(super) bindings: &'a HashMap<usize, usize>,
    pub(super) owner: &'a HashMap<usize, usize>,
    pub(super) next_group: &'a HashMap<usize, usize>,
    pub(super) open: &'a [BTreeSet<usize>],
    pub(super) effects: &'a [BTreeSet<usize>],
    pub(super) members: &'a [bool],
    pub(super) plan: &'a Constraints,
}

struct Analysis<'a> {
    p: &'a Program,
    x: &'a Index<'a>,
    src: Sources<'a>,
    evaluates: Vec<Vec<usize>>,
    direct: BTreeSet<usize>,
    steps: usize,
    refining: bool,
    picked: bool,
    // No approximation is committed when a call string is cut short.
    active: BTreeSet<usize>,
}
impl Analysis<'_> {
    fn tick(&mut self, depth: usize) -> Option<()> {
        self.steps = self.steps.checked_sub(1)?;
        (depth < 64).then_some(())
    }

    fn selected(&mut self, site: usize, env: &Env, depth: usize) -> Option<(usize, usize)> {
        let mut parts = self.x.children(site);
        match self.x.node(site).kind() {
            Kind::Choice => (),
            Kind::Call if self.src.native.get(&parts.next()?)?.0 == "if" => (),
            _ => return None,
        }
        let (guard, yes, no) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let n = self.x.node(guard);
        if !self.src.plan.conditions.contains(n) && super::super::constant_guard(n).is_none() {
            return None;
        }
        let Value::Boolean(flag) = self.value(guard, env, depth + 1)? else {
            return None;
        };
        self.picked = true;
        Some((guard, if flag { yes } else { no }))
    }

    fn value(&mut self, id: usize, env: &Env, depth: usize) -> Option<Value> {
        self.tick(depth)?;
        let x = self.x;
        let n = x.node(id);
        let (module, _, _) = &x.nodes.occurrences[id];
        let mut parts = x.children(id);
        match n.kind() {
            Kind::Definition if self.src.functions.contains_key(&id) => {
                Some(Value::Function(id, env.clone()))
            }
            Kind::Definition | Kind::Group | Kind::NamedArgument | Kind::ResultExpr => {
                self.value(parts.last()?, env, depth + 1)
            }
            Kind::Lambda => Some(Value::Function(id, env.clone())),
            Kind::Graph => Some(Value::LocalGraph),
            Kind::Literal => super::super::constant_guard(n)
                .map(Value::Boolean)
                .or_else(|| ebo_modules::string(n).map(Value::Text))
                .or_else(|| n.to_string().parse().ok().map(Value::Position)),
            Kind::Index => {
                let mut receiver = self.value(parts.next()?, env, depth + 1)?;
                for site in parts {
                    if !self.src.plan.index_keys.contains(x.node(site)) {
                        return None;
                    }
                    let Value::Position(i) = self.value(site, env, depth + 1)? else {
                        return None;
                    };
                    let (kind, slots) = match receiver {
                        Value::List(v) => ("List", v),
                        Value::Tuple(v) => ("Tuple", v),
                        _ => return None,
                    };
                    if contracts::native(kind)?.get("indexPolicy")? != "sequence" {
                        return None;
                    }
                    receiver = slots.get(i)?.value.clone();
                }
                Some(receiver)
            }
            Kind::Choice => {
                let (_, arm) = self.selected(id, env, depth)?;
                self.value(arm, env, depth + 1)
            }
            Kind::Block => {
                if let Some(out) = parts.find(|&i| x.node(i).kind() == Kind::ResultExpr) {
                    self.value(out, env, depth + 1)
                } else {
                    let m = self.p.module(*module).blocks.get(&n.text_range())?;
                    Some(Value::Module(*m, env.clone()))
                }
            }
            Kind::List => {
                let mut items = vec![];
                for item in parts {
                    if matches!(
                        x.node(item).kind(),
                        Kind::Generator | Kind::Guard | Kind::Spread
                    ) {
                        return None;
                    }
                    items.push(self.argument(item, env, depth + 1));
                }
                Some(Value::List(items.into()))
            }
            Kind::Record | Kind::Tuple => {
                let mut named = n.kind() == Kind::Record;
                let mut fields = BTreeMap::new();
                let mut ordered = vec![];
                for item in parts {
                    match x.node(item).kind() {
                        Kind::NamedArgument => {
                            named = true;
                            let key = x.node(item).first_token()?.text().to_owned();
                            let value = self.argument(x.children(item).next()?, env, depth + 1);
                            if fields.insert(key, value).is_some() {
                                return None;
                            }
                        }
                        Kind::Spread if self.src.plan.spreads.contains(x.node(item)) => {
                            match self.value(x.children(item).next()?, env, depth + 1)? {
                                Value::Record(extra) => {
                                    named = true;
                                    for (key, value) in extra.iter() {
                                        self.tick(depth)?;
                                        if fields.insert(key.clone(), value.clone()).is_some() {
                                            return None;
                                        }
                                    }
                                }
                                Value::Tuple(values) => {
                                    for arg in values.iter() {
                                        self.tick(depth)?;
                                        ordered.push(arg.clone());
                                    }
                                }
                                _ => return None,
                            }
                        }
                        Kind::Spread => return None,
                        _ => ordered.push(self.argument(item, env, depth + 1)),
                    }
                }
                if !named {
                    return Some(Value::Tuple(ordered.into()));
                }
                ordered.is_empty().then(|| Value::Record(fields.into()))
            }
            Kind::Reference | Kind::Lookup | Kind::Select | Kind::Projection => {
                if self.src.native.contains_key(&id) {
                    return Some(Value::Native(id));
                }
                if self.src.plan.iris.contains_key(n) {
                    return Some(Value::Iri);
                }
                if !self.src.plan.binders.contains_key(n)
                    && let Ok(ebo_modules::Target::Module(m)) = self.p.resolve_expr(*module, n)
                {
                    return Some(Value::Module(m, env.clone()));
                }
                let mut v = if matches!(n.kind(), Kind::Select | Kind::Projection) {
                    self.value(parts.next()?, env, depth + 1)?
                } else {
                    let dest = self.src.target[id]?;
                    match x.node(dest).kind() {
                        Kind::Parameter | Kind::Lambda | Kind::Generator => {
                            env.get(&dest)?.value.clone()
                        }
                        Kind::Definition => self.value(dest, env, depth + 1)?,
                        _ => return None,
                    }
                };
                let keys = self.src.plan.fields.get(n).cloned().unwrap_or_default();
                if keys.is_empty()
                    && (self.src.members[id]
                        || n.kind() == Kind::Select && n.children().count() == 1)
                {
                    return None;
                }
                if n.kind() == Kind::Projection {
                    if !self.src.plan.copies.contains(n) || keys.is_empty() {
                        return None;
                    }
                    let mut fields = BTreeMap::new();
                    for key in keys {
                        fields.insert(key.clone(), self.member(&v, id, &key)?);
                    }
                    return Some(Value::Record(fields.into()));
                }
                // A computed access can also become literal in this frame.
                if let Some(key) = parts.next() {
                    if ebo_modules::string(x.node(key)).is_none() {
                        for name in keys {
                            v = self.member(&v, id, &name)?.value;
                        }
                        let Value::Text(key) = self.value(key, env, depth + 1)? else {
                            return None;
                        };
                        return Some(self.member(&v, id, &key)?.value);
                    }
                    if keys.is_empty() {
                        return None;
                    }
                }
                for key in keys {
                    v = self.member(&v, id, &key)?.value;
                }
                Some(v)
            }
            Kind::Call => {
                let head = parts.next()?;
                let target = self.value(head, env, depth + 1)?;
                match target {
                    Value::Native(t) => {
                        let op = &self.src.native.get(&t)?.0;
                        let c = contracts::native(op)?;
                        match c.get("exportPolicy") {
                            Some("single") => return Some(Value::Single),
                            Some("merge") => {
                                let Value::List(items) =
                                    self.value(parts.next()?, env, depth + 1)?
                                else {
                                    return None;
                                };
                                return Some(Value::Merged(items));
                            }
                            _ => (),
                        }
                        if c.get("resultKind") == Some("Namespace") {
                            return Some(Value::Namespace(c.get("elementKind")?));
                        }
                        if matches!(c.get("resultKind"), Some("Graph" | "Snapshot")) {
                            return Some(Value::LocalGraph);
                        }
                        if op == "require" {
                            return self.value(parts.nth(1)?, env, depth + 1);
                        }
                        if op == "if" {
                            let (_, arm) = self.selected(id, env, depth)?;
                            return self.value(arm, env, depth + 1);
                        }
                        if x.children(id).count() != 2 {
                            return None;
                        }
                        let source = parts.next()?;
                        if x.node(source).kind() == Kind::Spread {
                            return None;
                        }
                        if c.get("choicesPosition") == Some("0") {
                            let Value::List(items) = self.value(source, env, depth + 1)? else {
                                return None;
                            };
                            Some(Value::Distribution(items))
                        } else if matches!(contracts::contract(op, true), Contract::Deferred) {
                            Some(Value::Deferred(
                                id,
                                Rc::new(self.argument(source, env, depth + 1)),
                            ))
                        } else {
                            None
                        }
                    }
                    other => {
                        let args = self.arguments(id, env, depth + 1)?;
                        let (t, frame, _) = self.bind(id, other, &args)?;
                        if let Some(&next) = self.src.next_group.get(&t) {
                            return Some(Value::Function(next, frame));
                        }
                        let definition = *self.src.owner.get(&t).unwrap_or(&t);
                        self.value(x.children(definition).last()?, &frame, depth + 1)
                    }
                }
            }
            _ => None,
        }
    }

    fn member(&self, value: &Value, site: usize, name: &str) -> Option<Argument> {
        match value {
            Value::Record(fields) => fields.get(name).cloned(),
            Value::Namespace(receiver) => Some(Argument {
                label: None,
                source: site,
                value: Value::Method(site, contracts::method(receiver, name)?),
            }),
            Value::Module(m, env) => {
                let id = self
                    .p
                    .public_id(
                        *m,
                        name,
                        self.x.nodes.occurrences[site].0,
                        self.x.node(site),
                    )
                    .ok()??;
                let def = self.x.ids.get(&self.p.binding(id).statement)?;
                // Forcing a value member can perform work. Its effects cannot
                // be omitted just because it returns a known function.
                self.src.functions.contains_key(def).then(|| Argument {
                    label: None,
                    source: *def,
                    value: Value::Function(*def, env.clone()),
                })
            }
            _ => None,
        }
    }
    fn argument(&mut self, site: usize, env: &Env, depth: usize) -> Argument {
        Argument {
            label: None,
            source: site,
            value: self.value(site, env, depth).unwrap_or_default(),
        }
    }
    fn arguments(&mut self, call: usize, env: &Env, depth: usize) -> Option<Vec<Argument>> {
        let mut args = vec![];
        for arg in self.x.children(call).skip(1) {
            let node = self.x.node(arg);
            if node.kind() != Kind::Spread {
                let mut value = self.argument(arg, env, depth);
                if node.kind() == Kind::NamedArgument {
                    value.label = Some(node.first_token()?.text().into());
                }
                args.push(value);
                continue;
            }
            if !self.src.plan.spreads.contains(node) {
                return None;
            }
            match self.value(self.x.children(arg).next()?, env, depth + 1)? {
                Value::Record(fields) => {
                    for (key, value) in fields.iter() {
                        self.tick(depth)?;
                        let mut value = value.clone();
                        value.label = Some(key.clone());
                        args.push(value);
                    }
                }
                Value::Tuple(values) => {
                    for item in values.iter() {
                        self.tick(depth)?;
                        args.push(item.clone());
                    }
                }
                _ => return None,
            }
        }
        Some(args)
    }

    fn callable(&self, site: usize, v: Value) -> Option<Value> {
        let kind = match v {
            Value::Module(..) => "Module",
            Value::Record(..) => "Record",
            _ => return Some(v),
        };
        let field = contracts::native(kind)?.get("callableMember")?;
        Some(self.member(&v, site, field)?.value)
    }

    fn bind(&self, site: usize, target: Value, args: &[Argument]) -> Option<BoundFrame> {
        let Value::Function(t, captured) = self.callable(site, target)? else {
            return None;
        };
        let mut frame = (*captured).clone();
        let params = self.src.functions.get(&t)?;
        let mut bound = vec![];
        let mut named = BTreeMap::new();
        let mut positional = vec![];
        for arg in args {
            if let Some(label) = &arg.label {
                if named.insert(label.as_str(), arg).is_some() {
                    return None;
                }
            } else if named.is_empty() {
                positional.push(arg);
            } else {
                return None;
            }
        }
        let skip = usize::from(
            named.is_empty()
                && self.src.bindings.get(&t).is_some_and(|&b| {
                    crate::inferred_parameter(self.p, self.p.binding(b), args.len()).is_some()
                }),
        );
        if params.len() != args.len() + skip {
            return None;
        }
        for (pos, &param) in params.iter().skip(skip).enumerate() {
            let param = param % self.x.ids.len();
            let actual = if let Some(&arg) = positional.get(pos) {
                arg
            } else {
                named.remove(self.x.node(param).first_token()?.text())?
            };
            frame.insert(param, actual.clone());
            bound.push((param, actual.source));
        }
        if !named.is_empty() {
            return None;
        }
        Some((t, frame.into(), bound))
    }

    // An inline lambda supplied directly to a finite iterator cannot be
    // called from elsewhere. Recover its lexical environment for the call
    // occurrence inside it, not just for the enclosing iterator's summary.
    // Fail the entire refinement if any possible input is missing or opaque.
    fn lexical_calls(&mut self, site: usize) -> Option<Vec<Invocation>> {
        let mut iterators = vec![];
        for lambda in self
            .x
            .node(site)
            .ancestors()
            .skip(1)
            .filter(|v| v.kind() == Kind::Lambda)
        {
            let Some(call) = lambda.parent().filter(|v| v.kind() == Kind::Call) else {
                continue;
            };
            let Some(head) = call.first_child() else {
                continue;
            };
            let Some((op, _)) = self.src.native.get(&self.x.ids[&head]) else {
                continue;
            };
            let Some(c) = contracts::native(op) else {
                continue;
            };
            let Some(pos) = c.callback() else { continue };
            if call.children().nth(pos + 1).as_ref() != Some(&lambda)
                || call
                    .children()
                    .any(|v| matches!(v.kind(), Kind::NamedArgument | Kind::Spread))
            {
                continue;
            }
            let draw = c.get("drawPosition");
            let Some(index) = draw.or_else(|| c.get("elementPosition")) else {
                continue;
            };
            let source = call.children().nth(index.parse::<usize>().ok()? + 1)?;
            iterators.push((self.x.ids[&lambda], self.x.ids[&source], draw.is_some()));
        }
        if iterators.is_empty() {
            return None;
        }
        let mut envs = vec![Env::default()];
        for (lambda, source, draw) in iterators.into_iter().rev() {
            let mut next = vec![];
            for env in envs {
                let choices = match (draw, self.value(source, &env, 0)?) {
                    (true, Value::Distribution(xs)) | (false, Value::List(xs)) => xs,
                    _ => return None,
                };
                if choices.is_empty() || next.len() + choices.len() > 64 {
                    return None;
                }
                for choice in choices.iter() {
                    self.tick(0)?;
                    let mut frame = (*env).clone();
                    frame.insert(lambda, choice.clone());
                    next.push(Rc::new(frame));
                }
            }
            envs = next;
        }
        envs.into_iter()
            .map(|env| {
                let mut result = self.call(site, &env, 0)?;
                result
                    .arguments
                    .extend(env.iter().map(|(&k, v)| (k, v.source)));
                Some(result)
            })
            .collect()
    }

    fn call(&mut self, site: usize, env: &Env, depth: usize) -> Option<Invocation> {
        self.tick(depth)?;
        let head = self.x.children(site).next()?;
        let target = self.value(head, env, depth + 1)?;
        let args = self.arguments(site, env, depth + 1)?;
        self.invoke(site, target, &args, depth + 1)
    }

    fn invoke(
        &mut self,
        site: usize,
        target: Value,
        args: &[Argument],
        depth: usize,
    ) -> Option<Invocation> {
        self.tick(depth)?;
        match self.callable(site, target)? {
            Value::Method(head, key) => {
                contracts::method_result(key, args.len())?;
                if !matches!(contracts::contract(key, args.len() == 1), Contract::Local) {
                    return None;
                }
                let mut frame = Invocation::new(site, head);
                frame.method = Some(key);
                Some(frame)
            }
            Value::Native(t) => {
                let mut result = Invocation::new(site, t);
                let op = &self.src.native.get(&t)?.0;
                let contract = contracts::native(op)?;
                match contracts::contract(op, args.len() == 1) {
                    Contract::Host => {
                        result.origins.insert(site);
                    }
                    Contract::Local | Contract::Deferred => {}
                    Contract::Member => {
                        let [namespace, key] = args else { return None };
                        let Value::Text(name) = &key.value else {
                            return None;
                        };
                        self.lookup_exports(&namespace.value, name, &mut result, depth + 1)?;
                    }
                    Contract::Match
                        if args
                            .first()
                            .is_some_and(|a| matches!(a.value, Value::LocalGraph)) => {}
                    Contract::Match
                        if args.first().is_some_and(|a| matches!(a.value, Value::Iri)) =>
                    {
                        result.origins.insert(site);
                    }
                    Contract::Callback(positions) => {
                        for &position in positions {
                            let callback = &args.get(position)?.value;
                            let source = |key| {
                                args.get(contract.get(key)?.parse::<usize>().ok()?)
                                    .map(|a| &a.value)
                            };
                            let inputs = match (source("drawPosition"), source("elementPosition")) {
                                (Some(Value::Distribution(xs)), _) | (_, Some(Value::List(xs))) => {
                                    xs.clone()
                                }
                                _ if contract.get("elementPosition").is_some()
                                    || contract.get("drawPosition").is_some() =>
                                {
                                    // A single unknown stands for an arbitrary element, never for a specific callback.
                                    let pos = contract
                                        .get("elementPosition")
                                        .or_else(|| contract.get("drawPosition"))?
                                        .parse::<usize>()
                                        .ok()?;
                                    Rc::new(vec![Argument {
                                        label: None,
                                        source: args.get(pos)?.source,
                                        value: Value::Unknown,
                                    }])
                                }
                                _ => return None,
                            };
                            if inputs.is_empty() {
                                return None;
                            }
                            for input in inputs.iter() {
                                let sub = self.invoke(
                                    site,
                                    callback.clone(),
                                    std::slice::from_ref(input),
                                    depth + 1,
                                )?;
                                result.children.push(sub);
                            }
                        }
                    }
                    Contract::Projection(pos) | Contract::Handlers(pos) => {
                        let Value::Record(fields) = &args.get(pos)?.value else {
                            return None;
                        };
                        if fields.is_empty() {
                            return None;
                        }
                        for handler in fields.values() {
                            let arg = Argument {
                                label: None,
                                source: args[pos].source,
                                value: Value::Unknown,
                            };
                            result.children.push(self.invoke(
                                site,
                                handler.value.clone(),
                                &[arg],
                                depth + 1,
                            )?);
                        }
                    }
                    _ => return None,
                }
                Some(result)
            }
            Value::Deferred(constructor, callback) => {
                let mut result = Invocation::new(site, constructor);
                result
                    .children
                    .push(self.invoke(site, callback.value.clone(), args, depth + 1)?);
                Some(result)
            }
            function @ Value::Function(..) => {
                let (t, env, bindings) = self.bind(site, function, args)?;
                let definition = *self.src.owner.get(&t).unwrap_or(&t);
                let mut result = Invocation::new(site, definition);
                result.arguments = bindings;
                if !self.src.next_group.contains_key(&t) {
                    if !self.active.insert(definition) {
                        return None;
                    }
                    let proof = self.visit(definition, &env, &mut result, depth + 1);
                    self.active.remove(&definition);
                    proof?;
                }
                Some(result)
            }
            _ => None,
        }
    }

    // candidates(ns, key) forces only the selected value exports. A function
    // export is obtained without entering its body. A merged namespace has
    // to account for every constituent, including ambiguous definitions.
    fn lookup_exports(
        &mut self,
        value: &Value,
        name: &str,
        ctx: &mut Invocation,
        depth: usize,
    ) -> Option<()> {
        self.tick(depth)?;
        match value {
            Value::Record(_) | Value::Single | Value::Namespace(_) => (),
            Value::Merged(items) => {
                for member in items.iter() {
                    self.lookup_exports(&member.value, name, ctx, depth + 1)?;
                }
            }
            Value::Module(module, env) => {
                let m = self.p.module(*module);
                let mut definitions = BTreeSet::new();
                if m.explicit() {
                    if let Some(id) = self
                        .p
                        .public_id(
                            *module,
                            name,
                            self.x.nodes.occurrences[ctx.site].0,
                            self.x.node(ctx.site),
                        )
                        .ok()?
                    {
                        definitions.insert(id);
                    }
                } else {
                    for id in m.declarations(name) {
                        let leaves = self.p.terminals(id);
                        if leaves.is_empty() {
                            return None;
                        }
                        definitions.extend(leaves);
                    }
                }
                for id in definitions {
                    let b = self.p.binding(id);
                    if b.kind == ebo_modules::KindOfBinding::Function {
                        continue;
                    }
                    let &def = self.x.ids.get(&b.statement)?;
                    self.visit(def, env, ctx, depth + 1)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
    fn visit(&mut self, site: usize, env: &Env, ctx: &mut Invocation, depth: usize) -> Option<()> {
        self.tick(depth)?;
        if let Some((guard, arm)) = self.selected(site, env, depth) {
            ctx.selected.insert(arm);
            self.visit(guard, env, ctx, depth + 1)?;
            return self.visit(arm, env, ctx, depth + 1);
        }
        if self.src.open[site].is_empty() && (!self.refining || self.src.effects[site].is_empty()) {
            ctx.depends.insert(site);
            return Some(());
        }
        if self.x.node(site).kind() == Kind::Call {
            let child = self.call(site, env, depth + 1)?;
            ctx.children.push(child);
        } else if self.direct.contains(&site) {
            ctx.origins.insert(site);
        }
        // Head/argument evaluation and forcing a lazy binding are independent
        // of dispatch. Keep these paths even for a closed local callback.
        for i in 0..self.evaluates[site].len() {
            let dep = self.evaluates[site][i];
            self.visit(dep, env, ctx, depth + 1)?;
        }
        Some(())
    }

    fn name(&self, ctx: &Invocation) -> NamedNode {
        if let Some(method) = ctx.method {
            return contracts::identity(method);
        }
        let site = ctx.target;
        self.src
            .native
            .get(&site)
            .map(|(_, iri)| iri)
            .unwrap_or_else(|| self.x.name(site))
            .clone()
    }

    fn emit(
        &self,
        ctx: Invocation,
        parent: &NamedNode,
        names: &mut Vec<NamedNode>,
        rows: &mut Vec<Triple>,
    ) {
        let site = self.x.name(ctx.site);
        let name = child(site, "context", names.len());
        names.push(name.clone());
        edge(rows, parent, "callContext", name.clone());
        edge(rows, &name, "type", e("CallContext"));
        edge(rows, &name, "contextSite", site.clone());
        edge(rows, &name, "contextTarget", self.name(&ctx));
        for (i, (formal, actual)) in ctx.arguments.into_iter().enumerate() {
            let binding = child(&name, "argument", i);
            edge(rows, &name, "boundArgument", binding.clone());
            edge(rows, &binding, "type", e("ArgumentBinding"));
            edge(
                rows,
                &binding,
                "formalParameter",
                self.x.name(formal).clone(),
            );
            edge(rows, &binding, "actualSource", self.x.name(actual).clone());
        }
        for arm in ctx.selected {
            edge(rows, &name, "selectedBranch", self.x.name(arm).clone());
        }
        for origin in ctx.origins {
            edge(rows, &name, "contextEffect", self.x.name(origin).clone());
        }
        for dep in ctx.depends {
            edge(rows, &name, "contextDependency", self.x.name(dep).clone());
        }
        for inner in ctx.children {
            self.emit(inner, &name, names, rows);
        }
    }
}

pub(super) fn specialize(
    p: &Program,
    x: &Index,
    src: Sources<'_>,
    rows: &mut Vec<Triple>,
) -> Vec<NamedNode> {
    let direct_effect = e("directEffect");
    let mut direct = BTreeSet::new();
    let mut evaluates = vec![Vec::new(); x.ids.len()];
    let ids: HashMap<_, _> = (0..x.ids.len()).map(|i| (x.name(i), i)).collect();
    for t in rows.iter() {
        if t.predicate == direct_effect
            && let NamedOrBlankNode::NamedNode(s) = &t.subject
            && let Some(&i) = ids.get(s)
        {
            direct.insert(i);
        }
        if matches!(
            t.predicate.as_str(),
            "urn:ebo:semantic:v1:evaluates" | "urn:ebo:semantic:v1:mayForce"
        ) && let (NamedOrBlankNode::NamedNode(s), Term::NamedNode(o)) = (&t.subject, &t.object)
            && let (Some(&i), Some(&j)) = (ids.get(s), ids.get(o))
        {
            evaluates[i].push(j);
        }
    }
    let mut analysis = Analysis {
        p,
        x,
        src,
        evaluates,
        direct,
        steps: 0,
        refining: false,
        picked: false,
        active: BTreeSet::new(),
    };
    let mut names = vec![];
    let mut replaced = HashMap::new();
    let mut local_matches = BTreeSet::new();
    let mut contextual = vec![];
    let mut remaining = 1_000_000usize;
    for (site, open) in analysis.src.open.iter().enumerate() {
        if x.node(site).kind() != Kind::Call
            || (open.is_empty()
                && (analysis.src.effects[site].is_empty()
                    || analysis.src.plan.conditions.is_empty()))
        {
            continue;
        }
        let budget = remaining.min(16_384);
        if budget == 0 {
            break;
        }
        analysis.steps = budget;
        analysis.refining =
            !analysis.src.effects[site].is_empty() && !analysis.src.plan.conditions.is_empty();
        analysis.picked = false;
        let proof = analysis
            .call(site, &Env::default(), 0)
            .map(|single| vec![single])
            .or_else(|| analysis.lexical_calls(site));
        remaining -= budget - analysis.steps;
        let Some(cases) = proof else {
            continue;
        };
        // A context is useful only for a dispatch or callback obligation.
        // An unresolved argument expression remains at the original site.
        if open.is_empty() && !analysis.picked {
            continue;
        }
        if !analysis.picked
            && !open.contains(&site)
            && cases
                .iter()
                .all(|ctx| ctx.children.is_empty() && analysis.src.open[ctx.target].is_empty())
        {
            continue;
        }
        let root = x.name(site);
        let targets = cases
            .iter()
            .map(|ctx| analysis.name(ctx))
            .collect::<BTreeSet<_>>();
        if !cases.is_empty()
            && cases.iter().all(|ctx| {
                !ctx.origins.contains(&site)
                    && analysis.src.native.get(&ctx.target).is_some_and(|(op, _)| {
                        matches!(contracts::contract(op, false), Contract::Match)
                    })
            })
        {
            local_matches.insert(root);
        }
        replaced.insert(root, targets);
        for ctx in cases {
            analysis.emit(ctx, root, &mut names, &mut contextual);
        }
    }
    rows.retain(|t| {
        let NamedOrBlankNode::NamedNode(site) = &t.subject else {
            return true;
        };
        // The generic match seed includes a possible network request.
        // Suppress it only if every input in this lexical context is local.
        if local_matches.contains(site)
            && (t.predicate == direct_effect
                || t.predicate == e("operation")
                    && matches!(&t.object,Term::Literal(v) if v.value()=="remoteMatch"))
        {
            return false;
        }
        if !replaced.contains_key(site) {
            return true;
        }
        !matches!(
            t.predicate.as_str(),
            "urn:ebo:semantic:v1:invokes"
                | "urn:ebo:semantic:v1:directUnknown"
                | "urn:ebo:semantic:v1:effectReason"
                | "urn:ebo:semantic:v1:possibleTarget"
                | "urn:ebo:semantic:v1:targetStatus"
        )
    });
    for (_, _, name) in &x.nodes.occurrences {
        if let Some(targets) = replaced.get(name) {
            edge(rows, name, "targetStatus", e("Resolved"));
            for target in targets {
                edge(rows, name, "possibleTarget", target.clone());
            }
        }
    }
    rows.extend(contextual);
    names
}
