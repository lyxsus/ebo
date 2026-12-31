//! A traversal can have a statically declared endpoint without having a
//! present, complete or unique value. Preserve the pending path in the type.
use super::{Id, Kind, Node, Program, Result, Scope, Signature, Types};

impl Types {
    // A numerical operator fails on an outstanding traversal. Its type on
    // success depends on the settled value, with an explicit prerequisite.
    pub(super) fn numeric_input(&mut self, ty: Id) -> Id {
        self.settled_input(ty, "arithmetic")
    }
    pub(super) fn settled_input(&mut self, ty: Id, operation: &str) -> Id {
        if let Some((kind, parts)) = &self.nodes[self.root(ty)]
            && kind.starts_with("byKind:")
        {
            // Both successful cases agree once the observation has settled.
            self.shapes.residuals.insert(format!(
                "{operation} requires a settled path value if the input is a path"
            ));
            return parts[2];
        }
        if let Some((kind, parts)) = &self.nodes[self.root(ty)]
            && kind == "IfSettled"
            && matches!(&self.nodes[self.root(parts[1])],Some((n,_)) if n=="Path")
        {
            self.shapes
                .residuals
                .insert(format!("{operation} requires a settled path value"));
            parts[0]
        } else {
            ty
        }
    }

    // Joining alternative results is different from checking an argument
    // for equality. A record field may still denote a pending traversal
    // on just one branch. Preserve that alternative in its own slot.
    pub(super) fn join_alternatives(&mut self, a: Id, b: Id, depth: usize) -> Result<Id> {
        if self.plan.is_some() && self.root(a) != self.root(b) {
            if depth > 128 || self.nodes.len() > 16384 {
                return Err("branch inference budget exceeded".into());
            }
            if let Some((left, xs)) = &self.nodes[self.root(a)]
                && let Some((right, ys)) = &self.nodes[self.root(b)]
                && left == right
                && xs.len() == ys.len()
                && (left.starts_with("record:")
                    || matches!(left.as_str(), "Tuple" | "FixedList" | "List"))
            {
                let (name, xs, ys) = (left.clone(), xs.clone(), ys.clone());
                let fields = xs
                    .into_iter()
                    .zip(ys)
                    .map(|(x, y)| self.join_alternatives(x, y, depth + 1))
                    .collect::<Result<_>>()?;
                return Ok(self.make(&name, fields));
            }
            if let Some(ty) = self.observation_join(a, b) {
                return ty;
            }
        }
        self.unify(a, b)?;
        Ok(self.joined_value(a, b))
    }

    fn observation_join(&mut self, a: Id, b: Id) -> Option<Result<Id>> {
        for (ty, other) in [(a, b), (b, a)] {
            if let Some((name, parts)) = &self.nodes[self.root(ty)]
                && name == "IfSettled"
                && matches!(&self.nodes[self.root(parts[1])],Some((n,_)) if n=="Path")
                && !matches!(&self.nodes[self.root(other)],Some((n,_)) if n=="IfSettled")
            {
                let expected = if self.nodes[self.root(other)].is_none() {
                    ty
                } else {
                    parts[0]
                };
                return Some(self.unify(expected, other).map(|_| ty));
            }
        }
        None
    }

    // A callback may have been analyzed before its caller supplied the
    // collection. Reduce the case only once its input is known and checked.
    pub(super) fn reduce_kind_cases(&mut self) -> Result<()> {
        for id in 0..self.nodes.len() {
            if id != self.root(id) {
                continue;
            }
            let Some((name, parts)) = &self.nodes[id] else {
                continue;
            };
            let Some(test) = name.strip_prefix("byKind:") else {
                continue;
            };
            let input = self.root(parts[0]);
            if let Some((actual, _)) = &self.nodes[input] {
                let result = if test == actual {
                    self.make("IfSettled", vec![parts[2], input])
                } else {
                    let ty = parts[2];
                    self.count_evidence(input, ty)?;
                    ty
                };
                self.parent[id] = result;
            } else if self
                .domains
                .bounds
                .get(&input)
                .is_some_and(|b| !b.allowed.contains(test))
            {
                self.parent[id] = parts[2];
            }
        }
        Ok(())
    }

    pub(super) fn path_member(&mut self, mut path: Id, keys: &[String]) -> Result<Id> {
        let plan = self.plan.clone().unwrap();
        for key in keys {
            let shape = self.path_shapes.get(&self.root(path));
            let Some(shape) = shape else {
                return Ok(self.make("Path", vec![]));
            };
            let field = shape
                .children()
                .find(|field| {
                    field.kind() == Kind::ShapeField
                        && field.first_token().is_some_and(|label| {
                            label.kind() != Kind::Iri
                                && label.text().rsplit("::").next() == Some(key)
                        })
                })
                .ok_or_else(|| format!("shape has no field {key}"))?;
            let endpoint = plan
                .endpoint_kinds
                .get(&field)
                .map(|name| self.make(name, vec![]));
            path = self.make("Path", endpoint.into_iter().collect());
            if let Some(nested) = plan.nested.get(&field) {
                self.path_shapes.insert(path, nested.clone());
            }
        }
        Ok(path)
    }

    // A nested binding may be inspected outside the frame that supplies
    // a free variable. Follow immutable aliases but never guess the value
    // of an enclosing parameter or an input supplied by a host.
    fn missing_context(
        &self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Option<(usize, Node)> {
        let plan = self.plan.as_ref()?;
        if n.descendants().any(|r| {
            plan.inputs.contains_key(&r)
                || plan
                    .binders
                    .get(&r)
                    .is_some_and(|(_, binder)| binder.kind() == Kind::Parameter)
                    && r.first_token()
                        .is_some_and(|t| !s.contains_key(ebo_syntax::first_part(t.text())))
        }) {
            return Some((m, n.clone()));
        }
        if d < 32
            && n.kind() == Kind::Reference
            && !s.contains_key(n.first_token().unwrap().text())
            && let Ok(super::Target::Declaration(id)) = p.resolve_expr(m, n)
            && p.binding(id).kind == ebo_modules::KindOfBinding::Value
            && let Some(body) = p.binding(id).body()
        {
            let b = p.binding(id);
            let scope = self.environments.get(&b.owner).cloned().unwrap_or_default();
            return self.missing_context(p, b.owner, &body, &scope, d + 1);
        }
        None
    }

    pub(super) fn observe_path(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let rule = plan.transfers.get(n)?.as_str();
        let op = p.native(m, &n.first_child()?)?;
        let contract = super::super::semantic::contracts::native(&op)?;
        if rule == "explain" {
            return Some(self.explanation(p, m, n, s, d, parts));
        }
        if rule == "view" {
            let shape = plan.views.get(n)?;
            let [_, subject] = parts else { return None };
            return Some((|| {
                if self.missing_context(p, m, subject, s, 0).is_some() {
                    self.shapes
                        .residuals
                        .insert("view requires the enclosing graph and subject".into());
                    let result = self.make("Path", vec![]);
                    self.path_shapes.insert(result, shape.clone());
                    return Ok(result);
                }
                let path = self.expr(p, m, subject, s, d + 1)?;
                if self.nodes[self.root(path)].is_none() {
                    let expected = self.make("Path", vec![]);
                    self.unify(path, expected)?;
                }
                if !matches!(&self.nodes[self.root(path)],Some((name,_)) if name=="Path") {
                    return Err("a shape view requires a graph-bound path".into());
                }
                let result = self.make("Path", vec![]);
                self.path_shapes.insert(result, shape.clone());
                Ok(result)
            })());
        }
        let arg = match (rule, parts) {
            ("unique" | "pathExists" | "count", [arg]) | ("otherwise", [arg, _]) => arg,
            _ => return None,
        };
        Some((|| {
            if rule == "count"
                && let Some((owner, body)) = self.missing_context(p, m, arg, s, 0)
            {
                self.shapes
                    .residuals
                    .insert("count requires a supplied collection or a settled path".into());
                let int = self.make(
                    contract.get("settledKind").ok_or("missing settled kind")?,
                    vec![],
                );
                // A declared collection result still determines the successful
                // count even when its contents depend on the enclosing frame.
                if body.kind() == Kind::Call
                    && let Some(head) = body.first_child()
                    && !plan.binders.contains_key(&head)
                    && let Some(name) = p.native(owner, &head)
                    && let Some(kind) = super::super::semantic::contracts::native(&name)
                        .and_then(|c| c.get("resultKind"))
                    && kind != "Path"
                    && contract.accepted.iter().any(|k| k == kind)
                {
                    self.contracts.insert(name);
                    return Ok(int);
                }
                let path = self.make("Path", vec![]);
                return Ok(self.make("IfSettled", vec![int, path]));
            }
            let ty = self.expr(p, m, arg, s, d + 1)?;
            if rule == "count" {
                let pending = contract.get("pendingKind").ok_or("missing pending kind")?;
                let Some((name, _)) = &self.nodes[self.root(ty)] else {
                    let settled = contract.get("settledKind").ok_or("missing settled kind")?;
                    self.domains.checks.push((ty, op));
                    let yes = self.make(settled, vec![]);
                    let path = self.make(pending, vec![]);
                    let open = self.make("IfSettled", vec![yes, path]);
                    return Ok(self.make(&format!("byKind:{pending}"), vec![ty, open, yes]));
                };
                if !contract.accepted.contains(name) {
                    return Err(format!("invalid {name} argument to count"));
                }
                if name != pending {
                    let result = self.make(
                        contract.get("settledKind").ok_or("missing settled kind")?,
                        vec![],
                    );
                    self.count_evidence(ty, result)?;
                    return Ok(result);
                }
            }
            if self.nodes[self.root(ty)].is_none() {
                let endpoint = self.var();
                let domain = self.make("Path", vec![endpoint]);
                self.unify(ty, domain)?;
            }
            let (name, params) = self.nodes[self.root(ty)]
                .clone()
                .ok_or("unresolved observation input")?;
            if name != "Path" {
                return Err(format!("invalid {name} argument to {rule}"));
            }
            let settled = match contract.get("settledKind") {
                Some(kind) => self.make(kind, vec![]),
                None => *params.first().ok_or("no declared path endpoint type")?,
            };
            if let [_, fallback] = parts {
                let other = self.expr(p, m, fallback, s, d + 1)?;
                self.unify(settled, other)?;
            }
            self.shapes
                .residuals
                .insert(format!("{rule} requires runtime path evidence"));
            Ok(self.make("IfSettled", vec![settled, ty]))
        })())
    }
}

impl Signature {
    pub(in crate::static_check) fn path_shape(&self, ty: Id) -> Option<&Node> {
        self.types.path_shapes.get(&ty)
    }
}
