//! Row unification for semantic reflection. A row tail is a type variable
//! ranging over fields disjoint from the prefix. Closing it never discards
//! fields, so an identity applied to a wider record returns the wider type.
use super::super::semantic::contracts;
use super::{BTreeMap, Id, Kind, Node, Program, Result, Scope, Signature, Target, Types};
use std::collections::BTreeSet;

type Fields = BTreeMap<String, Id>;
#[derive(Default)]
struct Row {
    fields: Fields,
    tail: Option<Id>,
}

impl Row {
    fn insert(&mut self, name: String, ty: Id) -> Result<()> {
        if self.fields.insert(name.clone(), ty).is_some() {
            return Err(format!("duplicate field {name}"));
        }
        Ok(())
    }
    fn parts(self) -> (String, Vec<Id>) {
        let prefix = if self.tail.is_some() {
            "row:"
        } else {
            "record:"
        };
        let names = self.fields.keys().cloned().collect::<Vec<_>>().join(",");
        (
            format!("{prefix}{names}"),
            self.fields.into_values().chain(self.tail).collect(),
        )
    }
}

impl Types {
    fn row_var(&mut self) -> Id {
        let v = self.var();
        self.lacks.insert(v, BTreeSet::new());
        v
    }

    fn row(&self, ty: Id) -> Result<Row> {
        let mut row = Row::default();
        let mut id = self.root(ty);
        loop {
            let Some((name, args)) = &self.nodes[id] else {
                row.tail = Some(id);
                return Ok(row);
            };
            if name == "RowUnion" {
                row.tail = Some(id);
                return Ok(row);
            }
            let Some(labels) = name
                .strip_prefix("record:")
                .or_else(|| name.strip_prefix("row:"))
            else {
                return Err(format!("expected structural fields, got {name}"));
            };
            for (key, &arg) in labels.split(',').filter(|k| !k.is_empty()).zip(args) {
                row.insert(key.to_owned(), arg)?;
            }
            if name.starts_with("record:") {
                return Ok(row);
            }
            id = self.root(*args.last().expect("row tail"));
        }
    }

    fn record(&mut self, row: Row) -> Result<Id> {
        if let Some(tail) = row.tail {
            let tail = self.root(tail);
            self.lacks
                .entry(tail)
                .or_default()
                .extend(row.fields.keys().cloned());
            if row.fields.is_empty() {
                return Ok(tail);
            }
        }
        let (name, args) = row.parts();
        Ok(self.make(&name, args))
    }

    pub(super) fn open_record<const N: usize>(&mut self, fields: [(&str, Id); N]) -> Result<Id> {
        let tail = self.row_var();
        self.record(Row {
            fields: fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            tail: Some(tail),
        })
    }

    fn constrain_tail(&mut self, id: Id, other: Id) -> Result<()> {
        if let Some(lacks) = self.lacks.remove(&id) {
            let row = self.row(other)?;
            if let Some(key) = row.fields.keys().find(|k| lacks.contains(*k)) {
                return Err(format!("duplicate field {key}"));
            }
            if let Some(t) = row.tail {
                self.lacks.entry(t).or_default().extend(lacks);
            }
        }
        Ok(())
    }

    // Pull the fields unique to each side into the other side's tail.
    // Any future extensions of either side now share one residual row.
    pub(super) fn unify_records(
        &mut self,
        a: Id,
        b: Id,
        pairs: &mut Vec<(Id, Id)>,
    ) -> Result<bool> {
        if self.nodes[a].is_none() {
            self.constrain_tail(a, b)?;
            return Ok(false);
        }
        let record = |id: Id| {
            self.nodes[id]
                .as_ref()
                .is_some_and(|(k, _)| k.starts_with("record:") || k.starts_with("row:"))
        };
        if !record(a) || !record(b) {
            return Ok(false);
        }
        let mut left = self.row(a)?;
        let mut right = self.row(b)?;
        left.fields.retain(|key, id| {
            if let Some(v) = right.fields.remove(key) {
                pairs.push((*id, v));
                false
            } else {
                true
            }
        });
        for (extra, tail) in [(&left.fields, right.tail), (&right.fields, left.tail)] {
            if tail.is_none()
                && let Some(name) = extra.keys().next()
            {
                return Err(format!("missing required field {name}"));
            }
        }
        match (left.tail, right.tail) {
            (None, None) => {}
            (Some(t), None) => pairs.push((t, self.record(right)?)),
            (None, Some(t)) => pairs.push((t, self.record(left)?)),
            (Some(x), Some(y)) if left.fields.is_empty() && right.fields.is_empty() => {
                pairs.push((x, y))
            }
            (Some(x), Some(y)) => {
                if x == y {
                    return Err("incompatible fields on the same row".into());
                }
                let shared = self.row_var();
                left.tail = Some(shared);
                right.tail = Some(shared);
                pairs.push((x, self.record(right)?));
                pairs.push((y, self.record(left)?));
            }
        }
        Ok(true)
    }

    pub(super) fn flatten_records(&mut self) -> Result<()> {
        // A later use of either input may have exposed more fields. Push
        // exclusions back through the union tree, outermost first.
        for id in (0..self.nodes.len()).rev() {
            let Some((name, args)) = &self.nodes[id] else {
                continue;
            };
            if name != "RowUnion" || self.root(id) != id {
                continue;
            }
            let left = self.row(args[0])?;
            let right = self.row(args[1])?;
            if left.tail.is_some() && left.tail == right.tail {
                return Err("the same open row was spread twice".into());
            }
            let banned = self.lacks.get(&id).cloned().unwrap_or_default();
            for (a, b) in [(&left, &right), (&right, &left)] {
                if let Some(key) = a
                    .fields
                    .keys()
                    .find(|k| banned.contains(*k) || b.fields.contains_key(*k))
                {
                    return Err(format!("duplicate field {key}"));
                }
                if let Some(tail) = a.tail {
                    let lacks = self.lacks.entry(tail).or_default();
                    lacks.extend(banned.iter().cloned());
                    lacks.extend(b.fields.keys().cloned());
                }
            }
        }
        for id in 0..self.nodes.len() {
            if self.root(id) == id
                && self.nodes[id]
                    .as_ref()
                    .is_some_and(|(k, _)| k.starts_with("row:"))
            {
                self.nodes[id] = Some(self.row(id)?.parts());
            }
        }
        Ok(())
    }

    // Resolve a native record contract from known row membership. An open
    // tail can prove presence but cannot in general prove absence.
    pub(super) fn record_contract(&mut self, op: &str, inputs: &[Id]) -> Result<Id> {
        let c = contracts::native(op).ok_or("missing record contract")?;
        let position = c
            .get("recordPosition")
            .map(|v| v.parse::<usize>().expect("record position"));
        let mut arity = 0;
        for (i, field) in ["firstInputKind", "secondInputKind"]
            .into_iter()
            .enumerate()
        {
            if let Some(kind) = c.get(field) {
                arity += 1;
                let actual = *inputs.get(i).ok_or("missing record contract input")?;
                let expected = self.make(kind, vec![]);
                self.unify(actual, expected)?;
            }
        }
        if inputs.len() != arity + usize::from(position.is_some()) {
            return Err("record contract arity mismatch".into());
        }
        let layout = if let Some(i) = position {
            let input = *inputs.get(i).ok_or("missing record argument")?;
            let row = self.row(input)?;
            let field = c.get("caseField").ok_or("missing case field")?;
            let branch = if row.fields.contains_key(field) {
                "presentLayout"
            } else if row.tail.is_none_or(|t| {
                self.lacks
                    .get(&self.root(t))
                    .is_some_and(|s| s.contains(field))
            }) {
                "absentLayout"
            } else {
                return Err(format!("open row may contain {field}"));
            };
            let name = c.get(branch).ok_or("missing branch layout")?;
            let layout = contracts::native(name).ok_or("unknown branch layout")?;
            self.contracts.insert(name.into());
            for (key, (kind, required)) in &layout.slots {
                if *required {
                    let actual = self.require_field(input, key)?;
                    let expected = self.make(kind, vec![]);
                    self.unify(actual, expected)?;
                }
            }
            layout
        } else {
            c
        };
        if let Some(kind) = c.get("resultKind") {
            self.shapes
                .residuals
                .insert(format!("{op} requires matching patch contents"));
            return Ok(self.make(kind, vec![]));
        }
        let mut row = Row::default();
        for (key, (kind, _)) in &layout.slots {
            row.insert(key.clone(), self.make(kind, vec![]))?;
        }
        self.record(row)
    }

    // get returns a tagged record. Only a closed row proves absence.
    pub(super) fn record_get(&mut self, ty: Id, key: Id) -> Result<Id> {
        let key = self
            .strings
            .get(&key)
            .ok_or("unresolved record lookup key")?;
        let row = self.row(ty)?;
        let value = row.fields.get(key).copied();
        if value.is_none() && row.tail.is_some() {
            return Err("lookup may find a field in the open row".into());
        }
        Ok(self.tagged_lookup(value))
    }

    pub(super) fn tagged_lookup(&mut self, value: Option<Id>) -> Id {
        let tag = self.make("String", vec![]);
        if let Some(value) = value {
            self.strings.insert(tag, "Some".into());
            self.make("record:tag,value", vec![tag, value])
        } else {
            self.strings.insert(tag, "None".into());
            self.make("record:tag", vec![tag])
        }
    }

    pub(super) fn record_entries(&mut self, ty: Id) -> Result<Id> {
        let row = self.row(ty)?;
        if row.tail.is_some() {
            return Err("entries requires a known set of fields".into());
        }
        let mut entries = Vec::new();
        for (name, value) in row.fields {
            let key = self.make("String", vec![]);
            self.strings.insert(key, name);
            entries.push(self.make("record:key,value", vec![key, value]));
        }
        Ok(self.make("FixedList", entries))
    }

    pub(super) fn require_field(&mut self, ty: Id, key: &str) -> Result<Id> {
        if let Some((name, _)) = &self.nodes[self.root(ty)]
            && self.row_source(name).is_some()
        {
            self.shapes
                .residuals
                .insert(format!("query rows must project {key}"));
            return Ok(self.make("Term", vec![]));
        }
        let row = self.row(ty)?;
        if let Some(&id) = row.fields.get(key) {
            return Ok(id);
        }
        let tail = row
            .tail
            .ok_or_else(|| format!("missing required field {key}"))?;
        let value = self.var();
        let next = self.row_var();
        let constraint = self.record(Row {
            fields: BTreeMap::from([(key.into(), value)]),
            tail: Some(next),
        })?;
        self.unify(tail, constraint)?;
        Ok(value)
    }

    // A symbolic selection is a type family, not a fresh variable that can
    // unify with any requested answer. Its receiver and key survive in the
    // scheme. A known application rechecks the actual receiver and key.
    pub(super) fn selection_parameter(&self, name: &str) -> Option<(&Node, bool)> {
        let (kind, key) = name.split_once(':')?;
        if !matches!(kind, "member" | "index") {
            return None;
        }
        Some((
            self.parameters.get(&key.parse::<usize>().ok()?)?,
            kind == "member",
        ))
    }

    fn dependent_selection(&mut self, receiver: Id, key: Id, member: bool) -> Result<Id> {
        let origin = self.origins.get(&key).copied().unwrap_or(key);
        if !member && let Some((site, domain)) = self.iteration_indices.get(&origin).cloned() {
            let rule = super::super::semantic::contracts::native(&domain)
                .ok_or("missing ordinal policy")?;
            if let Some(check) = rule.get("valueCheck") {
                self.shapes.residuals.insert(check.into());
            }
            self.contracts.insert(domain.clone());
            self.domains.checks.push((receiver, domain));
            let result = self.make(&format!("iteration:{origin}"), vec![receiver, key]);
            self.iteration_selections.insert(result, site);
            return Ok(result);
        }
        if !self.parameters.contains_key(&origin) {
            return Err("unresolved selector outside the parameter scope".into());
        }
        let kind = if member { "member" } else { "index" };
        if member {
            if let Some((name, _)) = &self.nodes[self.root(key)]
                && !matches!(name.as_str(), "String" | "IRI" | "Pattern" | "Relationship")
            {
                return Err("invalid selector type".into());
            }
            if let Some((name, _)) = &self.nodes[self.root(receiver)]
                && !matches!(name.as_str(), "Path" | "Module" | "Namespace" | "Optimizer")
                && !name.starts_with("record:")
                && !name.starts_with("row:")
            {
                return Err(format!("cannot select a member on {name}"));
            }
        }
        self.shapes
            .residuals
            .insert(format!("requires a valid {kind} for the supplied receiver"));
        Ok(self.make(&format!("{kind}:{origin}"), vec![receiver, key]))
    }

    pub(super) fn indexed_result(
        &mut self,
        receiver: Id,
        key: Id,
        site: &Node,
        position: Option<usize>,
    ) -> Result<Id> {
        if !self
            .plan
            .as_ref()
            .is_some_and(|plan| plan.index_keys.contains(site))
        {
            return Err("unresolved indexed type".into());
        }
        if let Some(pos) = position {
            self.shapes
                .residuals
                .insert(format!("receiver must support index {pos}"));
            Ok(self.make(&format!("at:{pos}"), vec![receiver]))
        } else {
            self.dependent_selection(receiver, key, false)
        }
    }

    // Only the Ebo-derived selection obligations may introduce new row fields.
    // A namespace, graph traversal or computed key is never a free type variable.
    pub(super) fn selection(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let mut keys = plan.fields.get(n).cloned().unwrap_or_default();
        let mut symbolic = None;
        if plan.dynamic_keys.contains(n) {
            let key = n.last_child()?;
            let arg = if key.kind() == Kind::Reference {
                *s.get(key.first_token()?.text())?
            } else {
                match self.expr(p, m, &key, s, d + 1) {
                    Ok(id) => id,
                    Err(reason) => return Some(Err(reason)),
                }
            };
            if let Some(value) = self.strings.get(&arg) {
                if !ebo_syntax::is_name(value) {
                    return Some(Err("invalid record key".into()));
                }
                keys.push(value.clone());
            } else {
                symbolic = Some(arg);
            }
        }
        if keys.is_empty() && symbolic.is_none() {
            return None;
        }
        let projection = n.kind() == Kind::Projection;
        let mut ty = match n.kind() {
            Kind::Reference | Kind::Lookup => {
                let text = n.first_token()?;
                let first = ebo_syntax::first_part(text.text());
                if let Some(&id) = s.get(first) {
                    id
                } else if let Some((owner, binder)) = plan.binders.get(n) {
                    // An independently inspected nested binding has no caller
                    // frame. Never use a global with the captured name.
                    if binder.kind() != Kind::Parameter {
                        return None;
                    }
                    let ann = binder.first_child()?.first_child()?;
                    self.product_annotation(p, *owner, &ann, s, d + 1)?
                } else {
                    let id = p.lexical(m, first, n).ok()??;
                    let b = p.binding(id);
                    if b.kind != ebo_modules::KindOfBinding::Value {
                        return None;
                    }
                    match self.binding(p, id, d + 1) {
                        Ok(id) => id,
                        Err(reason) => return Some(Err(reason)),
                    }
                }
            }
            Kind::Select | Kind::Projection => match self.expr(p, m, &n.first_child()?, s, d + 1) {
                Ok(id) => id,
                Err(reason) => return Some(Err(reason)),
            },
            _ => return None,
        };
        if !projection
            && keys.len() + usize::from(symbolic.is_some()) == 1
            && let Some((name, _)) = &self.nodes[self.root(ty)]
            && let Some(kind) = contracts::native(name).and_then(|c| c.get("memberKind"))
        {
            self.contracts.insert(name.clone());
            return Some((|| {
                if let Some(key) = symbolic {
                    let text = self.make("String", vec![]);
                    self.unify(key, text)?;
                }
                self.shapes
                    .residuals
                    .insert("the expanded member name must be a valid IRI".into());
                Ok(self.make(kind, vec![]))
            })());
        }
        if let Some(key) = symbolic {
            return Some((|| {
                for label in &keys {
                    ty = self.require_field(ty, label)?;
                }
                let source = self.origins.get(&key).unwrap_or(&key);
                if let Some(&(guard, yes, no)) = self.guarded_selectors.get(source) {
                    let mut field = |branch| {
                        let key = self
                            .strings
                            .get(&branch)
                            .filter(|s| ebo_syntax::is_name(s))
                            .cloned()
                            .ok_or("invalid guarded key")?;
                        self.require_field(ty, &key)
                    };
                    let a = field(yes)?;
                    let b = field(no)?;
                    return Ok(self.case(guard, a, b));
                }
                self.dependent_selection(ty, key, true)
            })());
        }
        if !projection
            && let [key] = keys.as_slice()
            && let Some((kind, args)) = &self.nodes[self.root(ty)]
            && kind == "Namespace"
            && let [family] = args.as_slice()
            && let Some((name, _)) = &self.nodes[self.root(*family)]
            && let Some(method) = super::super::semantic::contracts::method(name, key)
        {
            self.contracts.insert(method.into());
            return Some(Ok(self.make(method, vec![])));
        }
        if !projection
            && let [key, rest @ ..] = keys.as_slice()
            && let Some((kind, _)) = &self.nodes[self.root(ty)]
            && kind == "Optimizer"
            && let Some(member) = super::super::semantic::contracts::method(kind, key)
        {
            let contract = super::super::semantic::contracts::native(member)?;
            self.contracts.insert(member.into());
            return Some((|| {
                let mut value = if contract.get("resultPolicy") == Some("parameterTree") {
                    *self
                        .parameter_trees
                        .get(&self.root(ty))
                        .ok_or("unknown optimizer parameter tree")?
                } else {
                    self.make(
                        contract
                            .get("resultKind")
                            .ok_or("unknown optimizer member")?,
                        vec![],
                    )
                };
                for field in rest {
                    value = self.require_field(value, field)?;
                }
                Ok(value)
            })());
        }
        if !projection && matches!(&self.nodes[self.root(ty)],Some((k,_)) if k=="Path") {
            return Some(self.path_member(ty, &keys));
        }
        if projection && let Some(path) = self.projected_path(ty, n, keys.len()) {
            return Some(Ok(path));
        }
        if self.row(ty).is_err()
            && !matches!(&self.nodes[self.root(ty)],Some((name,_)) if self.row_source(name).is_some())
        {
            return None;
        }
        if n.kind() == Kind::Lookup && keys.len() <= n.first_token()?.text().matches("::").count() {
            return Some(Err("unresolved computed field".into()));
        }
        Some((|| {
            let mut result = Row::default();
            for key in &keys {
                let value = self.require_field(ty, key)?;
                if projection {
                    if !plan.copies.contains(n) {
                        return Err("missing projection rule".into());
                    }
                    result.insert(key.clone(), value)?;
                } else {
                    ty = value;
                }
            }
            if projection {
                self.record(result)
            } else {
                Ok(ty)
            }
        })())
    }

    pub(super) fn product(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Result<Id> {
        let mut row = Row::default();
        let mut ordered = vec![];
        let mut named = n.kind() == Kind::Record;
        for field in n.children() {
            if field.kind() == Kind::Spread {
                if !self
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.spreads.contains(&field))
                {
                    return Err("missing spread constraint".into());
                }
                let item =
                    self.expr(p, m, &field.first_child().ok_or("empty spread")?, s, d + 1)?;
                if let Some((name, args)) = &self.nodes[self.root(item)]
                    && name == "Tuple"
                {
                    ordered.extend_from_slice(args);
                    continue;
                }
                let more = self.row(item)?;
                row.tail = match (row.tail, more.tail) {
                    (Some(a), Some(b)) => {
                        if !self
                            .plan
                            .as_ref()
                            .is_some_and(|p| p.disjoint.contains(&field))
                        {
                            return Err("missing disjoint spread rule".into());
                        }
                        if n.kind() == Kind::Tuple
                            && !n.children().any(|v| v.kind() == Kind::NamedArgument)
                            && row.fields.is_empty()
                            && more.fields.is_empty()
                        {
                            return Err("ambiguous tuple or record spread".into());
                        }
                        self.lacks.entry(a).or_default();
                        self.lacks.entry(b).or_default();
                        Some(self.make("RowUnion", vec![a, b]))
                    }
                    (a, b) => a.or(b),
                };
                for (key, v) in more.fields {
                    row.insert(key, v)?;
                }
                named = true;
            } else if field.kind() == Kind::NamedArgument {
                let key = field
                    .first_token()
                    .ok_or("missing label")?
                    .text()
                    .to_owned();
                let value = self.expr(
                    p,
                    m,
                    &field.first_child().ok_or("missing field value")?,
                    s,
                    d + 1,
                )?;
                row.insert(key, value)?;
                named = true;
            } else {
                ordered.push(self.expr(p, m, &field, s, d + 1)?);
            }
        }
        if !named {
            return Ok(self.make("Tuple", ordered));
        }
        if !ordered.is_empty() {
            return Err("mixed positional and named fields".into());
        }
        self.record(row)
    }

    // Ebo applies positional arguments first and fills the remaining
    // formals by name. A spread with an open tail might supply duplicates.
    pub(super) fn ordered_arguments(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        formals: &[Node],
        s: &Scope,
        d: usize,
    ) -> Result<Vec<Id>> {
        let mut args = vec![];
        let mut named = Row::default();
        for part in n.children().skip(1) {
            match part.kind() {
                Kind::NamedArgument => {
                    let node = part.first_child().ok_or("missing named argument")?;
                    let formal = formals.iter().find(|v| {
                        v.first_token().unwrap().text() == part.first_token().unwrap().text()
                    });
                    let value = self.argument_value(p, m, &node, s, d, formal)?;
                    named.insert(part.first_token().unwrap().text().into(), value)?;
                }
                Kind::Spread => {
                    if !self.plan.as_ref().unwrap().spreads.contains(&part) {
                        return Err("missing spread constraint".into());
                    }
                    let item = self.expr(
                        p,
                        m,
                        &part.first_child().ok_or("missing spread argument")?,
                        s,
                        d + 1,
                    )?;
                    if let Some((name, items)) = &self.nodes[self.root(item)]
                        && name == "Tuple"
                        && named.fields.is_empty()
                    {
                        args.extend_from_slice(items);
                    } else {
                        let row = self.row(item)?;
                        if row.tail.is_some() {
                            return Err("spread has unresolved fields".into());
                        }
                        for (key, ty) in row.fields {
                            named.insert(key, ty)?;
                        }
                    }
                }
                _ if named.fields.is_empty() => {
                    args.push(self.argument_value(p, m, &part, s, d, formals.get(args.len()))?);
                }
                _ => return Err("positional argument after named argument".into()),
            }
        }
        for param in formals.iter().skip(args.len()) {
            let name = param.first_token().unwrap();
            args.push(
                named
                    .fields
                    .remove(name.text())
                    .ok_or_else(|| format!("missing argument {name}"))?,
            );
        }
        if !named.fields.is_empty() {
            return Err("unexpected named arguments".into());
        }
        if formals.len() != args.len() {
            return Err("incorrect application arity".into());
        }
        Ok(args)
    }

    pub(super) fn callable_field(&self, ty: Id) -> Option<Id> {
        let key = super::super::semantic::contracts::native("Record")?.get("callableMember")?;
        self.row(ty).ok()?.fields.get(key).copied()
    }

    pub(super) fn single_callable_field(&self, ty: Id) -> Option<Id> {
        let row = self.row(ty).ok()?;
        if row.fields.len() != 1 || row.tail.is_none() {
            return None;
        }
        self.callable_field(ty)
    }

    pub(super) fn product_annotation(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Option<Id> {
        if self.plan.is_none() || d > 64 || self.nodes.len() > 16384 {
            return None;
        }
        let Target::Record(owner, record) = p.resolve_expr(m, n).ok()? else {
            return None;
        };
        let mut fields = Fields::new();
        for f in record.children() {
            if f.kind() != Kind::NamedArgument {
                return None;
            }
            let key = f.first_token()?.text().to_owned();
            let expr = f.first_child()?;
            let ty = self.read_type(p, owner, &expr, s, d + 1)?;
            if fields.insert(key, ty).is_some() {
                return None;
            }
        }
        let tail = self.row_var();
        self.record(Row {
            fields,
            tail: Some(tail),
        })
        .ok()
    }
}

impl Signature {
    pub(in crate::static_check) fn selection_parameter(&self, name: &str) -> Option<(&Node, bool)> {
        self.types.selection_parameter(name)
    }
}
