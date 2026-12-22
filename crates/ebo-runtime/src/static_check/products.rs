//! Structural inspection only. Unresolved bundles are checked at the call.
use super::{
    BindingId, Checker, Kind, KindOfBinding, ModuleId, Native, Node, Params, Sort, Target, UNKNOWN,
    site,
};
use std::collections::{BTreeMap, BTreeSet};

type Fields = BTreeMap<String, (ModuleId, Node)>;

impl Checker<'_> {
    pub(super) fn captured(&self, node: &Node, name: &str) -> bool {
        node.ancestors().any(|n| match n.kind() {
            Kind::Definition => n
                .children()
                .filter(|p| p.kind() == Kind::Parameters)
                .flat_map(|p| p.children())
                .any(|p| p.first_token().unwrap().text() == name),
            Kind::Lambda => n.first_token().unwrap().text() == name,
            _ => false,
        }) || self.generated(node, name)
    }
    /// Whether a comprehension binds this name. A generator's source sees
    /// only the generators before it.
    pub(super) fn generated(&self, node: &Node, name: &str) -> bool {
        let at = node.text_range().start();
        node.ancestors()
            .filter(|n| n.kind() == Kind::List)
            .any(|list| {
                list.children()
                    .filter(|n| n.kind() == Kind::Generator)
                    .take_while(|g| !g.text_range().contains(at))
                    .any(|g| {
                        g.children_with_tokens()
                            .filter_map(|t| t.into_token())
                            .filter(|t| t.kind() == Kind::Name)
                            .nth(1)
                            .is_some_and(|binder| binder.text() == name)
                    })
            })
    }
    pub(super) fn named_call(&self, m: ModuleId, node: &Node, args: &Params, name: &str) -> bool {
        node.first_child().is_some_and(|head| {
            !args.contains_key(head.first_token().unwrap().text())
                && self.program.native(m, &head).as_deref() == Some(name)
        })
    }
    pub(super) fn callee(&self, m: ModuleId, head: &Node) -> Option<BindingId> {
        if !self.program.module(m).explicit() && head.kind() == Kind::Reference {
            return self.resolve(m, head.first_token()?.text());
        }
        if let Target::Declaration(id) = self.program.resolve_expr(m, head).ok()? {
            Some(id)
        } else {
            None
        }
    }

    pub(super) fn target_sort(&mut self, m: ModuleId, n: &Node, args: &Params) -> Sort {
        match self.program.resolve_expr(m, n) {
            Ok(Target::Module(_)) => "Module",
            Ok(Target::Record(..)) => "Record",
            Ok(Target::Projection(..)) if self.record_fields(m, n).is_some() => "Record",
            Ok(
                Target::Projection(..)
                | Target::Resources(..)
                | Target::Standard(Native::Namespace(_)),
            ) => "Namespace",
            Ok(Target::Standard(Native::Declaration(name)))
                if ebo_modules::standard::is_type(&name) =>
            {
                "Type"
            }
            Ok(Target::Standard(_)) => "Function",
            Ok(Target::Term(..)) => "IRI",
            Ok(Target::Field(owner, field)) => {
                self.kind(owner, &field.first_child().unwrap(), args)
            }
            Ok(Target::Declaration(id))
                if self.program.binding(id).kind == KindOfBinding::Function =>
            {
                "Function"
            }
            Ok(Target::Declaration(id)) => self.infer(id),
            _ => UNKNOWN,
        }
    }

    pub(super) fn record_fields(&self, m: ModuleId, n: &Node) -> Option<Fields> {
        self.fields(self.program.resolve_expr(m, n).ok()?, 0)
    }
    fn fields(&self, target: Target, depth: usize) -> Option<Fields> {
        if depth > 32 {
            return None;
        }
        match target {
            Target::Projection(source, keys) => {
                let mut fields = self.fields(*source, depth + 1)?;
                fields.retain(|key, _| keys.contains(key));
                Some(fields)
            }
            Target::Record(m, node) => {
                let mut fields = Fields::new();
                for child in node.children() {
                    let expr = child.first_child()?;
                    match child.kind() {
                        Kind::NamedArgument => {
                            fields.insert(child.first_token()?.text().into(), (m, expr));
                        }
                        Kind::Spread => fields.extend(
                            self.fields(self.program.resolve_expr(m, &expr).ok()?, depth + 1)?,
                        ),
                        _ => return None,
                    }
                }
                Some(fields)
            }
            _ => None,
        }
    }

    pub(super) fn inspect_product(&mut self, m: ModuleId, node: &Node) {
        let mut labels = BTreeSet::new();
        let mut positional = false;
        for member in node.children() {
            let keys = match member.kind() {
                Kind::Spread => {
                    let body = member.first_child().unwrap();
                    if let Some(fields) = self.record_fields(m, &body) {
                        fields.into_keys().collect::<Vec<_>>()
                    } else {
                        if self.kind(m, &body, &Params::new()) == "Tuple" {
                            positional = true
                        }
                        Vec::new()
                    }
                }
                Kind::NamedArgument => vec![member.first_token().unwrap().text().to_owned()],
                _ => {
                    positional = true;
                    Vec::new()
                }
            };
            for key in keys {
                if !labels.insert(key.clone()) {
                    self.diagnostic(m, &member, "T004", format!("duplicate field {key}"))
                }
            }
        }
        if positional && !labels.is_empty() {
            self.diagnostic(
                m,
                node,
                "T004",
                "cannot mix positional and named fields".into(),
            )
        }
    }
    pub(super) fn inspect_fields(&mut self, fields: Fields, depth: usize) {
        if depth > 32 {
            return;
        }
        for (label, (m, field)) in fields {
            if let Some(fields) = self.record_fields(m, &field) {
                self.inspect_fields(fields, depth + 1);
            } else {
                let sort = self.kind(m, &field, &Params::new());
                if !matches!(sort, "IRI" | "Type" | "Resource" | UNKNOWN) {
                    self.diagnostic(
                        m,
                        &field,
                        "T003",
                        format!("field {label} must be a type, got {sort}"),
                    );
                } else if sort == UNKNOWN
                    && field.kind() == Kind::Reference
                    && !self.program.module(m).declared_default
                    && !self.captured(&field, field.first_token().unwrap().text())
                    && self
                        .program
                        .lexical(m, field.first_token().unwrap().text(), &field)
                        .ok()
                        .flatten()
                        .is_none()
                {
                    self.diagnostic(
                        m,
                        &field,
                        "M003",
                        format!("unknown type {field} for field {label}"),
                    );
                }
            }
        }
    }

    pub(super) fn compare_fields(
        &mut self,
        required: Fields,
        actual: Fields,
        caller: ModuleId,
        site: &Node,
        name: &str,
        depth: usize,
    ) {
        if depth > 32 {
            return;
        }
        for (label, (owner, ty)) in required {
            let Some((m, value)) = actual.get(&label) else {
                self.diagnostic(
                    caller,
                    site,
                    "T001",
                    format!("{name} is missing required field {label}"),
                );
                continue;
            };
            let path = format!("{name}::{label}");
            if let Some(nested) = self.record_fields(owner, &ty) {
                if let Some(fields) = self.record_fields(*m, value) {
                    self.compare_fields(nested, fields, *m, value, &path, depth + 1)
                }
            } else if let Some(sort) = self.primitive(owner, &ty, &Params::new()) {
                let actual = self.kind(*m, value, &Params::new());
                self.compare_kinds(*m, value, actual, sort, &path)
            }
        }
    }
    pub(super) fn static_tuple(&self, m: ModuleId, node: &Node) -> Option<Vec<(ModuleId, Node)>> {
        let (owner, tuple) = if node.kind() == Kind::Tuple {
            (m, node.clone())
        } else {
            let Target::Declaration(id) = self.program.resolve_expr(m, node).ok()? else {
                return None;
            };
            let b = self.program.binding(id);
            (b.owner, b.body()?)
        };
        if tuple.kind() != Kind::Tuple || tuple.children().any(|n| n.kind() == Kind::Spread) {
            return None;
        }
        Some(tuple.children().map(|n| (owner, n)).collect())
    }
    pub(super) fn user_call(
        &mut self,
        m: ModuleId,
        n: &Node,
        args: &Params,
        id: BindingId,
        name: &str,
    ) {
        let b = self.program.binding(id);
        let params = b.parameters();
        let mut ordered = Vec::new();
        let mut named = Fields::new();
        for arg in n.children().skip(1) {
            let mut fields = Fields::new();
            let mut positional = Vec::new();
            match arg.kind() {
                Kind::NamedArgument => {
                    fields.insert(
                        arg.first_token().unwrap().text().into(),
                        (m, arg.first_child().unwrap()),
                    );
                }
                Kind::Spread => {
                    let expr = arg.first_child().unwrap();
                    if let Some(f) = self.record_fields(m, &expr) {
                        fields = f
                    } else if let Some(v) = self.static_tuple(m, &expr) {
                        positional = v
                    } else {
                        self.report.deferred.push((
                            site(m, &arg),
                            format!("check unpacked arguments of {name} at runtime"),
                        ));
                        return;
                    }
                }
                _ => positional.push((m, arg.clone())),
            }
            if !positional.is_empty() && !named.is_empty() {
                self.diagnostic(
                    m,
                    &arg,
                    "R003",
                    "positional arguments must precede labels".into(),
                );
                return;
            }
            ordered.extend(positional);
            for (key, value) in fields {
                if named.insert(key.clone(), value).is_some() {
                    self.diagnostic(m, &arg, "R003", format!("duplicate argument {key}"));
                    return;
                }
            }
        }
        let implicit = named
            .is_empty()
            .then(|| crate::inferred_parameter(self.program, b, ordered.len()))
            .flatten();
        let params = &params[usize::from(implicit.is_some())..];
        if named.is_empty() && params.len() != ordered.len() || params.len() < ordered.len() {
            self.diagnostic(
                m,
                n,
                "P001",
                format!(
                    "{name} expects {} arguments, got {}",
                    params.len(),
                    ordered.len() + named.len()
                ),
            );
            return;
        }
        for label in named.keys() {
            match params.iter().position(|p| p.text() == label) {
                None => self.diagnostic(m, n, "P001", format!("unknown argument {label}")),
                Some(i) if i < ordered.len() => {
                    self.diagnostic(m, n, "P001", format!("duplicate argument {label}"))
                }
                _ => (),
            }
        }
        let mut earlier = Params::new();
        let mut concrete = BTreeMap::new();
        if let Some(t) = implicit {
            let (owner, node) = &ordered[0];
            let sort = self.kind(*owner, node, args);
            if matches!(sort, "Int" | "Bool" | "String" | "Graph" | "IRI" | "Bytes") {
                concrete.insert(t.clone(), sort);
            }
            earlier.insert(t, UNKNOWN);
        }
        for (i, param) in params.iter().enumerate() {
            let Some((caller, value)) = ordered.get(i).or_else(|| named.get(param.text())) else {
                self.diagnostic(m, n, "P001", format!("missing argument {}", param.text()));
                continue;
            };
            if let Some(ann) = param.parent().unwrap().first_child() {
                let ty = self.annotation(b.owner, &ann, &earlier);
                if self.primitive(b.owner, &ty, &earlier) == Some("Type") {
                    if let Some(sort @ ("Int" | "String" | "Bool")) =
                        self.primitive(*caller, value, args)
                    {
                        concrete.insert(param.text().to_string(), sort);
                    }
                } else if let Some(&expected) = concrete.get(&ty.text().to_string()) {
                    self.require(
                        *caller,
                        value,
                        args,
                        &format!("{name} argument {}", param.text()),
                        &[expected],
                    );
                }
                self.compare(
                    (b.owner, &ann, &earlier),
                    (*caller, value, args),
                    &format!("{name} argument {}", param.text()),
                    true,
                );
            }
            earlier.insert(param.text().to_owned(), UNKNOWN);
        }
    }
}
impl Checker<'_> {
    /// Called only when the receiver's export set is known statically.
    pub(super) fn callable_target(
        &mut self,
        m: ModuleId,
        node: &Node,
        target: Target,
    ) -> Option<Target> {
        if !matches!(
            target,
            Target::Module(_) | Target::Record(..) | Target::Projection(..)
        ) {
            return Some(target);
        }
        match self.program.member_target(m, node, target, "apply") {
            Ok(value) => Some(value),
            Err(e) => {
                self.diagnostic(
                    m,
                    node,
                    e.code,
                    format!("calling a namespace requires public apply ({})", e.message),
                );
                None
            }
        }
    }
    pub(super) fn check_members(
        &mut self,
        m: ModuleId,
        node: &Node,
        actual: Target,
        required: &crate::types::Type,
        name: &str,
    ) {
        use crate::{
            capability::{Status, signature},
            types::Type,
        };
        match required {
            Type::Arrow(..) => {
                let Some(target) = self.callable_target(m, node, actual) else {
                    return;
                };
                if let Target::Declaration(id) = target
                    && self.program.binding(id).kind == KindOfBinding::Function
                {
                    let can = signature(self.program, id, 0, required);
                    match can.status {
                        Status::Established => (),
                        Status::Refuted => {
                            self.diagnostic(m, node, "T001", format!("{name}: {}", can.reason()))
                        }
                        _ => self.report.deferred.push((site(m, node), can.reason())),
                    }
                } else if matches!(target, Target::Field(..) | Target::Term(..)) {
                    self.diagnostic(
                        m,
                        node,
                        "T001",
                        format!("{name} requires a callable member"),
                    )
                } else {
                    self.report.deferred.push((
                        site(m, node),
                        format!("{name} requires a {required} callable at runtime"),
                    ))
                }
            }
            Type::Both(a, b) => {
                self.check_members(m, node, actual.clone(), a, name);
                self.check_members(m, node, actual, b, name);
            }
            Type::Product(fields) => {
                for (key, ty) in fields.iter() {
                    let member = if let Target::Declaration(id) = actual
                        && self.program.binding(id).kind == KindOfBinding::Function
                        && key == "apply"
                    {
                        actual.clone()
                    } else {
                        match self.program.member_target(m, node, actual.clone(), key) {
                            Ok(t) => t,
                            Err(e) => {
                                self.diagnostic(
                                    m,
                                    node,
                                    e.code,
                                    format!("{name} requires public member {key} ({})", e.message),
                                );
                                continue;
                            }
                        }
                    };
                    self.check_members(m, node, member, ty, &format!("{name}::{key}"))
                }
            }
            Type::Primitive(expected) => {
                let sort = match actual {
                    Target::Field(owner, n) => {
                        self.kind(owner, &n.first_child().unwrap(), &Params::new())
                    }
                    Target::Declaration(id)
                        if self.program.binding(id).kind != KindOfBinding::Function =>
                    {
                        self.infer(id)
                    }
                    _ => UNKNOWN,
                };
                self.compare_kinds(
                    m,
                    node,
                    sort,
                    if *expected == "Tensor" {
                        "DenseTensor"
                    } else {
                        expected
                    },
                    name,
                )
            }
            _ => (),
        }
    }
}
