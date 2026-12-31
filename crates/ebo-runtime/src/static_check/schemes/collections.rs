//! Higher-order collection calls and the structural results of RDF queries.
use super::{Id, Kind, Node, Program, Result, Scope, Target, Types};

#[derive(Clone)]
pub(super) enum Callback {
    Declaration(Id),
    Lambda(usize, Node, Scope),
}

impl Types {
    pub(super) fn row_source(&self, name: &str) -> Option<&Node> {
        self.row_sources
            .get(&name.strip_prefix("columns:")?.parse::<Id>().ok()?)
    }

    // Unlike a fresh polymorphic row, Columns(r) is fixed by the projection
    // of r. Reuse the caller's column evidence without mixing Rows values
    // merely because their types unify.
    fn projected_fields(&mut self, call: &Node, input: Id) -> Result<Id> {
        let plan = self.plan.clone().unwrap();
        let use_site = plan.row_sources.get(call).ok_or("missing row source")?;
        let source = self.origins.get(&input).copied().unwrap_or(input);
        if self.nodes[self.root(input)].is_none() {
            let expected = self.make("Rows", vec![]);
            self.unify(input, expected)?;
        }
        if self.sort(input) != "Rows" {
            return Err("rowRecords requires rows".into());
        }
        let columns = plan.columns.get(call).or_else(|| {
            self.row_sources
                .get(&source)
                .and_then(|v| plan.columns.get(v))
        });
        let Some(columns) = columns else {
            let origin = self.parameters.get(&source).unwrap_or(use_site);
            self.row_sources
                .entry(source)
                .or_insert_with(|| origin.clone());
            return Ok(self.make(&format!("columns:{source}"), vec![input]));
        };
        if !columns.iter().all(|key| ebo_syntax::is_name(key)) {
            return Err("unsupported projected column".into());
        }
        let labels = columns.iter().cloned().collect::<Vec<_>>().join(",");
        let terms = columns.iter().map(|_| self.make("Term", vec![])).collect();
        Ok(self.make(&format!("record:{labels}"), terms))
    }

    // A parameter used exclusively in calls never needs to escape with
    // one monomorphic type. Keep its source until we know each invocation's
    // arguments, including values such as field names and branch guards.
    pub(super) fn argument_value(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        formal: Option<&Node>,
    ) -> Result<Id> {
        if let Some(formal) = formal {
            let plan = self.plan.as_ref().unwrap();
            if plan.type_binders.contains(formal) {
                return self.type_actual(p, m, n, s, d + 1);
            }
            if plan.called_only.contains(formal) {
                let callback = if n.kind() == Kind::Lambda {
                    Some(Callback::Lambda(m, n.clone(), s.clone()))
                } else if !plan.binders.contains_key(n)
                    && let Ok(Target::Declaration(id)) = p.resolve_expr(m, n)
                    && p.binding(id).kind == ebo_modules::KindOfBinding::Function
                    && !self.active.contains_key(&id)
                {
                    Some(Callback::Declaration(id))
                } else {
                    None
                };
                if let Some(callback) = callback {
                    let id = self.make("Callback", vec![]);
                    self.callbacks.insert(id, callback);
                    if self.active.len() == 1
                        && let Some(trace) = &mut self.trace
                    {
                        trace.push((n.clone(), id));
                    }
                    return Ok(id);
                }
            }
        }
        self.expr(p, m, n, s, d + 1)
    }

    pub(super) fn callback_source(&self, head: &Node, s: &Scope) -> Option<(Id, Callback)> {
        if head.kind() != Kind::Reference {
            return None;
        }
        let id = self.root(*s.get(head.first_token()?.text())?);
        Some((id, self.callbacks.get(&id)?.clone()))
    }

    pub(super) fn instance(&mut self, callback: Id, site: &Node, f: Id) -> Result<()> {
        if self.occurs(callback, f) {
            return Err("recursive callback type".into());
        }
        self.nodes[callback].as_mut().unwrap().1.push(f);
        self.instances.insert(self.root(f), site.clone());
        Ok(())
    }

    fn list_item(&mut self, list: Id) -> Result<Id> {
        let element = self.var();
        let domain = self.make("List", vec![element]);
        self.unify(list, domain)?;
        Ok(element)
    }

    pub(super) fn callback(
        &mut self,
        p: &Program,
        m: usize,
        head: &Node,
        s: &Scope,
        d: usize,
        args: &[Id],
    ) -> Result<Id> {
        if let [arg] = args
            && let Some(token) = head.first_token()
            && !s.contains_key(ebo_syntax::first_part(token.text()))
            && let Some(op) = p.native(m, head)
            && let Some(result) = self.scalar_call(&op, *arg)
        {
            self.contracts.insert(op);
            if self.active.len() == 1 {
                let f = self.make("fn", vec![*arg, result]);
                if let Some(trace) = &mut self.trace {
                    trace.push((head.clone(), f));
                }
            }
            return Ok(result);
        }
        if let Some((ty, source)) = self.callback_source(head, s) {
            let (f, result) = match source {
                Callback::Declaration(id) => {
                    let f = self.instantiate(p, id, d + 1, args)?;
                    (f, self.apply(f, args)?)
                }
                Callback::Lambda(owner, lambda, scope) => {
                    let result = self.callback(p, owner, &lambda, &scope, d + 1, args)?;
                    let mut parts = args.to_vec();
                    parts.push(result);
                    (self.make("fn", parts), result)
                }
            };
            self.instance(ty, &head.parent().unwrap(), f)?;
            return Ok(result);
        }
        if let Some(closure) = self.deferred_derivative(p, m, head, s) {
            return self.apply_derivative(p, closure, d, args);
        }
        if let Ok(Target::Declaration(id)) = p.resolve_expr(m, head)
            && p.binding(id).kind == ebo_modules::KindOfBinding::Function
        {
            return self.call_with(p, id, head, d, args);
        }
        if head.kind() == Kind::Lambda
            && let [arg] = args
        {
            let mut inner = s.clone();
            let name = head.first_token().ok_or("missing lambda parameter")?;
            inner.insert(name.text().to_owned(), *arg);
            let result = self.expr(
                p,
                m,
                &head.last_child().ok_or("missing lambda body")?,
                &inner,
                d + 1,
            )?;
            if self.active.len() == 1 {
                let f = self.make("fn", vec![*arg, result]);
                if let Some(trace) = &mut self.trace {
                    trace.push((head.clone(), f));
                }
            }
            return Ok(result);
        }
        let f = self.expr(p, m, head, s, d + 1)?;
        self.apply(f, args)
    }

    // Elements have values as well as types. Do not merge boolean guards,
    // field names or dimensions merely because their type variables unify.
    pub(super) fn remember_elements(&mut self, list: Id, items: Vec<Id>) {
        self.shapes.remember_length(list, items.len());
        if let [first, _, ..] = items.as_slice() {
            let item = self.without_value(*first);
            self.nodes[list].as_mut().unwrap().1[0] = item;
        }
        if (1..=32).contains(&items.len())
            && items.iter().all(|i| {
                self.booleans.contains_key(i)
                    || self.strings.contains_key(i)
                    || self.shapes.has_value(*i)
            })
        {
            self.elements.insert(list, items);
        }
    }

    fn known_elements(&self, list: Id) -> Option<Vec<Id>> {
        let source = self.origins.get(&list).copied().unwrap_or(list);
        if let Some(elements) = self.elements.get(&source) {
            return Some(elements.clone());
        }
        let ty = self.root(list);
        let items = self.positions.get(&ty).or_else(|| {
            let (kind, items) = self.nodes[ty].as_ref()?;
            (kind == "FixedList").then_some(items)
        })?;
        (1..=32).contains(&items.len()).then(|| items.clone())
    }

    // Ebo sequences can be heterogeneous. Unifying positions speculatively
    // can constrain otherwise independent parameters or leave partial bindings
    // on failure. Compare the type DAG first without changing any variables.
    pub(super) fn positional_list(&mut self, items: &[Id]) -> Option<Id> {
        self.plan.as_ref()?;
        let (&first, rest) = items.split_first()?;
        let mut seen = std::collections::BTreeSet::new();
        let mut pending = rest.iter().map(|&id| (first, id)).collect::<Vec<_>>();
        while let Some((a, b)) = pending.pop() {
            let pair = (self.root(a), self.root(b));
            if pair.0 == pair.1 || !seen.insert(pair) {
                continue;
            }
            if let (Some((left, xs)), Some((right, ys))) =
                (&self.nodes[pair.0], &self.nodes[pair.1])
                && left == right
                && xs.len() == ys.len()
            {
                pending.extend(xs.iter().copied().zip(ys.iter().copied()));
                continue;
            }
            let kind = super::super::semantic::contracts::native("List")?.get("positionalKind")?;
            self.contracts.insert("List".into());
            let list = self.make(kind, items.to_vec());
            self.shapes.remember_length(list, items.len());
            return Some(list);
        }
        // An outer collection of parameter groups has two index levels.
        // Keep each group's own positional refinements before unification
        // can collapse equal element types from different groups.
        if items
            .iter()
            .all(|id| self.positions.contains_key(&self.root(*id)))
        {
            let coarse = self.without_value(first);
            let list = self.make("List", vec![coarse]);
            self.shapes.remember_length(list, items.len());
            self.positions.insert(list, items.to_vec());
            return Some(list);
        }
        None
    }

    fn mapped_list(&mut self, items: Vec<Id>) -> Result<Id> {
        if let Some(list) = self.tensor_list(&items) {
            return Ok(list);
        }
        if let Some(list) = self.positional_list(&items) {
            return Ok(list);
        }
        let first = items[0];
        for &item in items.iter().skip(1) {
            self.unify(first, item)?;
        }
        let list = self.make("List", vec![first]);
        self.remember_elements(list, items);
        Ok(list)
    }

    pub(super) fn collection(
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
        if !matches!(
            rule,
            "map"
                | "rowRecords"
                | "group"
                | "index"
                | "distinct"
                | "triples"
                | "record"
                | "recordCase"
                | "emptyMap"
                | "insertKey"
                | "removeKey"
                | "lookupKey"
                | "entries"
        ) {
            return None;
        }
        Some((|| {
            let element = match (rule, parts) {
                ("record" | "recordCase", _) => {
                    let op = n
                        .first_child()
                        .and_then(|head| p.native(m, &head))
                        .ok_or("missing record operation")?;
                    let inputs = parts
                        .iter()
                        .map(|v| self.expr(p, m, v, s, d + 1))
                        .collect::<Result<Vec<_>>>()?;
                    return self.record_contract(&op, &inputs);
                }
                ("emptyMap", []) => return Ok(self.empty_map()),
                ("insertKey" | "removeKey", [map, key, rest @ ..]) => {
                    let input = self.expr(p, m, map, s, d + 1)?;
                    let ty = self.expr(p, m, key, s, d + 1)?;
                    let value = match (rule, rest) {
                        ("insertKey", [v]) => Some(self.expr(p, m, v, s, d + 1)?),
                        ("removeKey", []) => None,
                        _ => return Err("invalid map update".into()),
                    };
                    return self.update_map(input, key, ty, value);
                }
                ("lookupKey", [record, key]) => {
                    let record = self.expr(p, m, record, s, d + 1)?;
                    let ty = self.expr(p, m, key, s, d + 1)?;
                    if self.is_map(record) {
                        return self.map_get(record, key, ty);
                    }
                    return self.record_get(record, ty);
                }
                ("entries", [record]) => {
                    let record = self.expr(p, m, record, s, d + 1)?;
                    if self.is_map(record) {
                        return self.map_entries(record);
                    }
                    return self.record_entries(record);
                }
                ("map", [mapper, items]) => {
                    let domain = self.expr(p, m, items, s, d + 1)?;
                    // Ebo restricts a traversal to one subject for each call.
                    // A subsequent map reuses that axis and the prior result.
                    if let Some((kind, args)) = &self.nodes[self.root(domain)]
                        && let Some(op) = n.first_child().and_then(|head| p.native(m, &head))
                        && let Some(policy) = super::super::semantic::contracts::native(&op)
                        && policy.accepted.contains(kind)
                    {
                        let wrapper = policy
                            .get("axisResult")
                            .ok_or("missing mapped result kind")?;
                        let (arg, axis) = if kind == wrapper {
                            (
                                *args.first().ok_or("missing mapped element")?,
                                self.mapped_from
                                    .get(&self.root(domain))
                                    .unwrap_or(items)
                                    .clone(),
                            )
                        } else {
                            self.shapes
                                .residuals
                                .insert("map requires a settled subject axis".into());
                            (domain, items.clone())
                        };
                        let element = self.callback(p, m, mapper, s, d + 1, &[arg])?;
                        let result = self.make(wrapper, vec![element]);
                        self.mapped_from.insert(result, axis);
                        return Ok(result);
                    }
                    if let Some(xs) = self.known_elements(domain) {
                        let ys = xs
                            .into_iter()
                            .map(|x| self.callback(p, m, mapper, s, d + 1, &[x]))
                            .collect::<Result<_>>()?;
                        return self.mapped_list(ys);
                    }
                    let arg = self.list_item(domain)?;
                    let element = self.callback(p, m, mapper, s, d + 1, &[arg])?;
                    let list = self.make("List", vec![element]);
                    if let Some(n) = self
                        .shapes
                        .known_length(self.origins.get(&domain).copied().unwrap_or(domain))
                    {
                        self.shapes.remember_length(list, n);
                    }
                    return Ok(list);
                }
                ("rowRecords", [input]) => {
                    let ty = self.expr(p, m, input, s, d + 1)?;
                    let row = self.projected_fields(n, ty)?;
                    let count = self.make("Int", vec![]);
                    self.make("record:fields,witnesses", vec![row, count])
                }
                ("triples", [input]) => {
                    let ty = self.expr(p, m, input, s, d + 1)?;
                    if !matches!(self.sort(ty), "Graph" | "Snapshot") {
                        return Err("triples requires a graph or snapshot".into());
                    }
                    let object = self.make("Term", vec![]);
                    let predicate = self.make("IRI", vec![]);
                    let subject = self.make("Term", vec![]);
                    self.make(
                        "record:object,predicate,subject",
                        vec![object, predicate, subject],
                    )
                }
                ("distinct", [input]) => {
                    let ty = self.expr(p, m, input, s, d + 1)?;
                    self.list_item(ty)?
                }
                ("group" | "index", [items, field]) => {
                    let ty = self.expr(p, m, items, s, d + 1)?;
                    let row = self.list_item(ty)?;
                    let name = ebo_modules::string(field)
                        .filter(|v| ebo_syntax::is_name(v))
                        .ok_or("unknown grouping key")?;
                    let key = self.require_field(row, &name)?;
                    if rule == "group" {
                        self.make("record:items,key", vec![ty, key])
                    } else {
                        self.make("record:key,value", vec![key, row])
                    }
                }
                _ => return Err("unsupported collection application".into()),
            };
            Ok(self.make("List", vec![element]))
        })())
    }

    pub(super) fn comprehension(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Result<Id> {
        let mut parts = n.children();
        let out = parts.next().ok_or("missing list element")?;
        let mut scope = s.clone();
        for part in parts {
            let expr = part.first_child().ok_or("missing comprehension clause")?;
            let value = self.expr(p, m, &expr, &scope, d + 1)?;
            match part.kind() {
                Kind::Generator => {
                    let name = part
                        .children_with_tokens()
                        .filter_map(|n| n.into_token())
                        .filter(|v| v.kind() == Kind::Name)
                        .nth(1)
                        .ok_or("missing generator binding")?;
                    let item = self.list_item(value)?;
                    scope.insert(name.text().to_owned(), item);
                    if self.active.len() == 1
                        && let Some(trace) = &mut self.trace
                    {
                        trace.push((part, item));
                    }
                }
                Kind::Guard => {
                    let expected = self.make("Bool", vec![]);
                    self.unify(value, expected)?;
                }
                _ => return Err("unsupported comprehension clause".into()),
            }
        }
        let result = self.expr(p, m, &out, &scope, d + 1)?;
        Ok(self.make("List", vec![result]))
    }
}
