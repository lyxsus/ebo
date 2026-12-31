//! Type-valued arguments. A witness is local to one instantiation of the
//! declaration. Its uses share the witness, including inside products and
//! arrow types. Never evaluate an Ebo expression to obtain a type.
use super::{Id, Kind, Node, Program, Result, Scope, Target, Types, operator};

impl Types {
    pub(super) fn call_with(
        &mut self,
        p: &Program,
        id: Id,
        head: &Node,
        d: usize,
        args: &[Id],
    ) -> Result<Id> {
        let f = self.instantiate(p, id, d + 1, args)?;
        if self.active.len() == 1
            && let Some(trace) = &mut self.trace
        {
            trace.push((head.clone(), f));
        }
        self.apply(f, args)
    }
    pub(super) fn value_alias(&mut self, id: Id, value: Id) {
        if let Some(&v) = self.booleans.get(&value) {
            self.booleans.insert(id, v);
        }
        if let Some(v) = self.strings.get(&value).cloned() {
            self.strings.insert(id, v);
        }
        let origin = self.origins.get(&value).copied().unwrap_or(value);
        self.origins.insert(id, origin);
        if !self.parameters.contains_key(&id) {
            self.shapes.alias(id, value);
        }
    }
    pub(super) fn guard(&self, n: &Node, s: &Scope) -> Option<Id> {
        if !self.plan.as_ref()?.conditions.contains(n) {
            return None;
        }
        let id = *s.get(n.first_token()?.text())?;
        let id = self.origins.get(&id).copied().unwrap_or(id);
        self.parameters.contains_key(&id).then_some(id)
    }
    pub(super) fn guard_value(&self, n: &Node, s: &Scope) -> Option<bool> {
        super::constant_guard(n).or_else(|| {
            if !self.plan.as_ref()?.conditions.contains(n) {
                return None;
            }
            self.booleans.get(s.get(n.first_token()?.text())?).copied()
        })
    }
    pub(super) fn case_parameter(&self, name: &str) -> Option<&Node> {
        self.parameters
            .get(&name.strip_prefix("case:")?.parse::<usize>().ok()?)
    }
    // A join preserves the type without identifying either branch as the
    // selected value. In particular two strings need not select the same
    // field and two integers need not select the same tuple item.
    pub(super) fn joined_value(&mut self, a: Id, b: Id) -> Id {
        if self.plan.is_none()
            || self.origins.get(&a).unwrap_or(&a) == self.origins.get(&b).unwrap_or(&b)
        {
            return a;
        }
        self.without_value(a)
    }

    // A type join does not select a value from either branch. This applies
    // recursively to the fields of a homogeneous collection element. Share
    // the type variables but give scalar witnesses fresh value identities.
    pub(super) fn without_value(&mut self, id: Id) -> Id {
        fn project(t: &mut Types, id: Id, seen: &mut super::BTreeMap<Id, Id>) -> Id {
            let root = t.root(id);
            if let Some(&found) = seen.get(&root) {
                return found;
            }
            let out = t.var();
            seen.insert(root, out);
            if let Some((name, args)) = &t.nodes[root]
                && (name.starts_with("record:")
                    || name.starts_with("row:")
                    || matches!(name.as_str(), "Tuple" | "List" | "FixedList" | "Map"))
            {
                let (name, args) = (name.clone(), args.clone());
                let values = args.into_iter().map(|arg| project(t, arg, seen)).collect();
                t.nodes[out] = Some((name, values));
            } else {
                t.parent[out] = root;
            }
            out
        }
        project(self, id, &mut super::BTreeMap::new())
    }

    pub(super) fn case(&mut self, param: Id, a: Id, b: Id) -> Id {
        let x = self.root(a);
        let y = self.root(b);
        if x == y
            || self.nodes[x].as_ref().is_some_and(|(k, items)| {
                items.is_empty()
                    && self.nodes[y]
                        .as_ref()
                        .is_some_and(|(j, v)| j == k && v.is_empty())
            })
        {
            let joined = self.joined_value(a, b);
            let literal_keys = self.strings.contains_key(&a) && self.strings.contains_key(&b);
            let indices =
                self.shapes.index_constant(a).is_some() && self.shapes.index_constant(b).is_some();
            if joined != a && (literal_keys || indices) {
                self.guarded_selectors.insert(joined, (param, a, b));
            }
            return joined;
        }
        self.make(&format!("case:{param}"), vec![a, b])
    }
    pub(super) fn witness(&mut self, ty: Id) -> Id {
        self.make("Type", vec![ty])
    }

    pub(super) fn read_type(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Option<Id> {
        if d > 64 || self.nodes.len() > 16384 {
            return None;
        }
        let plan = self.plan.clone()?;
        if plan.type_uses.contains(n) {
            let actual = *s.get(n.first_token()?.text())?;
            let (kind, args) = self.nodes[self.root(actual)].as_ref()?;
            return (kind == "Type" && args.len() == 1).then(|| args[0]);
        }
        match n.kind() {
            Kind::Group => return self.read_type(p, m, &n.first_child()?, s, d + 1),
            Kind::Tuple => {
                let items = n
                    .children()
                    .map(|v| self.read_type(p, m, &v, s, d + 1))
                    .collect::<Option<_>>()?;
                return Some(self.make("Tuple", items));
            }
            Kind::Binary if operator(n).kind() == Kind::Arrow => {
                let input = n.first_child()?;
                let mut args = if input.kind() == Kind::Tuple {
                    input
                        .children()
                        .map(|v| self.read_type(p, m, &v, s, d + 1))
                        .collect::<Option<Vec<_>>>()?
                } else {
                    vec![self.read_type(p, m, &input, s, d + 1)?]
                };
                args.push(self.read_type(p, m, &n.last_child()?, s, d + 1)?);
                return Some(self.make("fn", args));
            }
            Kind::Binary if operator(n).kind() == Kind::Amp => {
                let a = self.read_type(p, m, &n.first_child()?, s, d + 1)?;
                let b = self.read_type(p, m, &n.last_child()?, s, d + 1)?;
                if self.sort(a) != "Record" || self.sort(b) != "Record" {
                    return None;
                }
                self.unify(a, b).ok()?;
                return Some(a);
            }
            Kind::Call if p.native(m, &n.first_child()?).as_deref() == Some("if") => {
                let parts = n.children().skip(1).collect::<Vec<_>>();
                let [flag, yes, no] = parts.as_slice() else {
                    return None;
                };
                if let Some(v) = self.guard_value(flag, s) {
                    return self.read_type(p, m, if v { yes } else { no }, s, d + 1);
                }
                let param = self.guard(flag, s)?;
                let a = self.read_type(p, m, yes, s, d + 1)?;
                let b = self.read_type(p, m, no, s, d + 1)?;
                return Some(self.case(param, a, b));
            }
            Kind::Call => {
                let Target::Declaration(id) = p.resolve_expr(m, &n.first_child()?).ok()? else {
                    return None;
                };
                let b = p.binding(id);
                let mut groups = b
                    .statement
                    .children()
                    .filter(|v| v.kind() == Kind::Parameters);
                let formals = groups.next()?;
                if groups.next().is_some() || formals.children().count() != n.children().count() - 1
                {
                    return None;
                }
                let mut scope = self.environments.get(&b.owner).cloned().unwrap_or_default();
                for (formal, actual) in formals.children().zip(n.children().skip(1)) {
                    let arg = if plan.type_binders.contains(&formal) {
                        let ty = self.read_type(p, m, &actual, s, d + 1)?;
                        self.witness(ty)
                    } else if plan.booleans.contains(&formal) {
                        if let Some(flag) = self.guard_value(&actual, s) {
                            let ty = self.make("Bool", vec![]);
                            self.booleans.insert(ty, flag);
                            ty
                        } else {
                            self.guard(&actual, s)?
                        }
                    } else {
                        return None;
                    };
                    scope.insert(formal.first_token()?.text().into(), arg);
                }
                return self.read_type(p, b.owner, &b.body()?, &scope, d + 1);
            }
            Kind::Index => return self.dense(p, m, n, s),
            _ => (),
        }
        if let Some(name) = p.native(m, n).filter(|v| ebo_modules::standard::is_type(v)) {
            let args = if name == "List" {
                vec![self.var()]
            } else {
                vec![]
            };
            return Some(self.make(&name, args));
        }
        if let Target::Declaration(id) = p.resolve_expr(m, n).ok()? {
            let b = p.binding(id);
            if b.kind == ebo_modules::KindOfBinding::Function {
                return None;
            }
            let scope = self.environments.get(&b.owner).cloned().unwrap_or_default();
            return self.read_type(p, b.owner, &b.body()?, &scope, d + 1);
        }
        self.product_annotation(p, m, n, s, d + 1)
    }

    // Keep implicit inference aligned with program::calls::infer_type.
    // A list's element variable, for example, is not a runtime type witness.
    fn implicit_type(&self, ty: Id, d: usize) -> bool {
        if d > 64 {
            return false;
        }
        let Some((name, args)) = &self.nodes[self.root(ty)] else {
            return false;
        };
        matches!(
            name.as_str(),
            "Bool" | "Int" | "String" | "IRI" | "Graph" | "Bytes"
        ) || ((name == "Tuple" || name.starts_with("record:"))
            && args.iter().all(|&v| self.implicit_type(v, d + 1)))
    }

    pub(super) fn type_actual(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Result<Id> {
        let arg = self
            .read_type(p, m, n, s, d + 1)
            .ok_or("unresolved type argument")?;
        let witness = self.witness(arg);
        if self.active.len() == 1 {
            self.type_arguments.push((n.clone(), arg));
            if let Some(trace) = &mut self.trace {
                trace.push((n.clone(), witness));
            }
        }
        Ok(witness)
    }

    pub(super) fn dependent_call(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Option<Result<Id>> {
        // Supply all visible stages before analyzing the body. In
        // select(r)(key), the receiver and the key may become known at
        // different calls. Keep a separate function type for each stage.
        let mut stages = vec![n.clone()];
        let mut head = n.first_child()?;
        while head.kind() == Kind::Call {
            stages.push(head.clone());
            head = head.first_child()?;
        }
        stages.reverse();
        use super::collections::Callback;
        let (id, callback) = match self.callback_source(&head, s) {
            Some((ty, Callback::Declaration(id))) => (id, Some(ty)),
            Some((ty, Callback::Lambda(owner, lambda, scope))) => {
                return Some((|| {
                    if stages.len() != 1 || n.children().count() != 2 {
                        return Err("unsupported lambda application".into());
                    }
                    let arg = self.expr(p, m, &n.last_child().unwrap(), s, d + 1)?;
                    let result = self.callback(p, owner, &lambda, &scope, d + 1, &[arg])?;
                    let f = self.make("fn", vec![arg, result]);
                    self.instance(ty, n, f)?;
                    Ok(result)
                })());
            }
            None => {
                if self.plan.as_ref()?.binders.contains_key(&head) {
                    return None;
                }
                let Target::Declaration(id) = p.resolve_expr(m, &head).ok()? else {
                    return None;
                };
                (id, None)
            }
        };
        let b = p.binding(id);
        if b.kind != ebo_modules::KindOfBinding::Function || self.active.contains_key(&id) {
            return None;
        }
        let groups = b
            .statement
            .children()
            .filter(|v| v.kind() == Kind::Parameters)
            .collect::<Vec<_>>();
        if stages.len() > groups.len() {
            return None;
        }
        Some((|| {
            let mut actuals = vec![];
            let mut ends = vec![];
            for (call, group) in stages.iter().zip(groups) {
                let implicit = call
                    .children()
                    .skip(1)
                    .all(|v| !matches!(v.kind(), Kind::NamedArgument | Kind::Spread))
                    && crate::inferred_parameter(p, b, call.children().count() - 1).is_some();
                let formals = group
                    .children()
                    .skip(usize::from(implicit))
                    .collect::<Vec<_>>();
                let args = self.ordered_arguments(p, m, call, &formals, s, d)?;
                if implicit {
                    let ty = args[0];
                    if !self.implicit_type(ty, 0) {
                        return Err("unresolved implicit type argument".into());
                    }
                    if self.active.len() == 1 {
                        self.type_arguments.push((call.clone(), ty));
                    }
                    actuals.push(self.witness(ty));
                }
                actuals.extend(args);
                ends.push(actuals.len());
            }
            let mut f = self.instantiate(p, id, d + 1, &actuals)?;
            if let Some(ty) = callback {
                self.instance(ty, n, f)?;
            }
            let mut start = 0;
            for (stage, end) in stages.iter().zip(ends) {
                if self.active.len() == 1
                    && let Some(trace) = &mut self.trace
                {
                    trace.push((stage.first_child().unwrap(), f));
                }
                f = self.apply(f, &actuals[start..end])?;
                start = end;
            }
            Ok(f)
        })())
    }
}
