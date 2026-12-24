use super::{Engine, Env, Value};
use crate::types::{Contract, Field, Status, Type};
use ebo_core::Pattern;
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use std::collections::HashSet;

impl Engine<'_> {
    pub(super) fn contracts(
        &mut self,
        env: &Env,
        node: &Node,
        pattern: &Pattern,
    ) -> Result<Vec<Contract>> {
        let mut contracts = Vec::new();
        for (out, col) in node
            .children()
            .filter(|n| n.kind() == Kind::Output)
            .zip(pattern.columns())
        {
            let Some(ann) = out.first_child() else {
                continue;
            };
            let expr = ann.first_child().unwrap();
            let ty = self.type_expr(env, &expr)?;
            contracts.push(Contract {
                slot: col.slot.value,
                site: self.site(env, &expr),
                ty,
            });
        }
        Ok(contracts)
    }

    pub(super) fn type_expr(&mut self, env: &Env, node: &Node) -> Result<Type> {
        if self.depth >= 80 {
            return Err(self.error(env, node, "T003", "type expression depth exceeded"));
        }
        self.depth += 1;
        let result = self.lower_type(env, node);
        self.depth -= 1;
        result?.bounded().map_err(|f| self.fault(env, node, f))
    }

    pub(super) fn primitive(&self, env: &Env, n: &Node) -> Option<Type> {
        let mut item = n.clone();
        while item.kind() == Kind::Group {
            item = item.first_child()?;
        }
        Type::primitive(&self.native_name(env, &item)?)
    }

    // A declared Type gives an expression a type context, including primitive
    // names which would otherwise denote IRIs. The caller owns the argument
    // expression, the callee owns the annotation.
    pub(super) fn argument(
        &mut self,
        env: &Env,
        expr: &Node,
        decl: &Env,
        ann: Option<&Node>,
    ) -> Result<Value> {
        if ann
            .and_then(|n| n.first_child())
            .and_then(|n| self.primitive(decl, &n))
            == Some(Type::Primitive("Type"))
        {
            self.type_expr(env, expr).map(|t| Value::Type(t.into()))
        } else {
            self.eval(env, expr)
        }
    }

    fn lower_type(&mut self, env: &Env, node: &Node) -> Result<Type> {
        match node.kind() {
            Kind::Group => return self.type_expr(env, &node.first_child().unwrap()),
            Kind::Tuple => {
                let items = node
                    .children()
                    .map(|item| self.type_expr(env, &item))
                    .collect::<Result<Vec<_>>>()?;
                return Ok(Type::Tuple(items.into()));
            }
            Kind::Structure => {
                let mut fields = Vec::new();
                let mut seen = HashSet::new();
                for field in node.children() {
                    let p = field.first_child().unwrap();
                    let predicate = self.rdf(env, &p)?;
                    if !seen.insert(predicate.clone()) {
                        return Err(self.error(
                            env,
                            &p,
                            "T003",
                            format!("duplicate structural field {predicate}"),
                        ));
                    }
                    let expected = self.type_expr(env, &field.last_child().unwrap())?;
                    let k = field.last_token().unwrap().kind();
                    fields.push(Field {
                        predicate,
                        expected,
                        required: !matches!(k, Kind::Question | Kind::Star),
                        many: matches!(k, Kind::Plus | Kind::Star),
                    });
                }
                fields.sort_by(|a, b| a.predicate.cmp(&b.predicate));
                return Ok(Type::Record(fields.into()));
            }
            Kind::Binary => {
                let op = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                    .unwrap();
                let first = node.first_child().unwrap();
                let a = self.type_expr(env, &first)?;
                let a = if op.kind() == Kind::Arrow && first.kind() == Kind::Tuple {
                    let Type::Tuple(items) = a else {
                        unreachable!()
                    };
                    Type::arguments(items.to_vec()).into()
                } else {
                    a.into()
                };
                let b = self.type_expr(env, &node.last_child().unwrap())?.into();
                return match op.kind() {
                    Kind::Amp => Ok(Type::Both(a, b)),
                    Kind::Pipe => Ok(Type::Either(a, b)),
                    Kind::Arrow => Ok(Type::Arrow(a, b)),
                    _ => Err(self.error(env, node, "T003", "expected &, | or -> between types")),
                };
            }
            Kind::Reference => {
                if let Some(ty) = self.primitive(env, node) {
                    return Ok(ty);
                }
                // A colon or type operator already says that a class follows.
                let token = node.first_token().unwrap();
                let owner = self.module_of(env.instance);
                let m = self.program.module(owner);
                if m.explicit()
                    && m.declared_default
                    && token.kind() == Kind::Name
                    && !env.locals.contains_key(token.text())
                    && self.program.lexical(owner, token.text(), node)?.is_none()
                {
                    return self
                        .rdf(env, node)
                        .and_then(|i| Type::named(i).map_err(|f| self.fault(env, node, f)));
                }
            }
            Kind::Call
            | Kind::Lookup
            | Kind::Select
            | Kind::Projection
            | Kind::Record
            | Kind::Block => (),
            _ => {
                return Err(self.error(
                    env,
                    node,
                    "T003",
                    "expected a class, datatype, structural type or type expression",
                ));
            }
        }
        let value = self.eval(env, node)?;
        if let Value::Shape(shape) = value {
            return shape.record_type(self, env, node);
        }
        self.as_type(env, node, value)
    }

    pub(super) fn as_type(&self, env: &Env, node: &Node, value: Value) -> Result<Type> {
        match value {
            Value::Type(t) => Ok(*t),
            Value::Tuple(items) => {
                let types = items
                    .into_iter()
                    .map(|item| self.as_type(env, node, item))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Type::Tuple(types.into()))
            }
            Value::Record(fields) => {
                let mut contract = std::collections::BTreeMap::new();
                for (key, val) in fields {
                    let field = self.as_type(env, node, val).map_err(|mut e| {
                        e.notes.push(format!("checking field {key} as a type"));
                        e
                    })?;
                    contract.insert(key, field);
                }
                Ok(Type::Product(contract.into()))
            }
            Value::Exact(ref atom) if let crate::exact::Atom::Domain(d) = &**atom => {
                Type::primitive(&d.to_string()).ok_or_else(|| {
                    self.error(
                        env,
                        node,
                        "T003",
                        format!("{d} is not a supported value contract"),
                    )
                })
            }
            Value::Native(ebo_modules::standard::Native::Declaration(ty))
                if ty.as_str() == "Float32" =>
            {
                Ok(Type::Primitive("Float32"))
            }
            Value::Native(ebo_modules::standard::Native::Declaration(ty))
                if ty.as_str() == "Float64" =>
            {
                Ok(Type::Primitive("Float64"))
            }
            Value::Iri(i) => Type::named(i).map_err(|f| self.fault(env, node, f)),
            v => Err(self.error(
                env,
                node,
                "T003",
                format!("expected a type, got {}", v.kind()),
            )),
        }
    }

    pub(super) fn enforce(
        &mut self,
        env: &Env,
        ann: &Node,
        value: &mut Value,
        name: &str,
    ) -> Result<()> {
        let expr = ann.first_child().unwrap();
        let mut scope = None;
        let mut target = expr.clone();
        if expr.kind() == Kind::Call
            && expr
                .first_child()
                .is_some_and(|head| self.native_name(env, &head).as_deref() == Some("at"))
        {
            let args: Vec<_> = expr.children().skip(1).collect();
            if args.len() != 2 || args.iter().any(|n| n.kind() == Kind::NamedArgument) {
                return Err(self.error(
                    env,
                    &expr,
                    "T003",
                    "use at(view, Type) for a graph-scoped annotation",
                ));
            }
            scope = Some(self.view_arg(env, &args[0])?);
            target = args[1].clone();
        }
        if self.dense_contract(env, &target, value, name)?
            || self.matrix_contract(env, &target, value, name)?
        {
            return Ok(());
        }
        let ty = self.type_expr(env, &target)?;
        self.enforce_value(env, &target, scope.as_deref(), value, &ty, name)
    }

    pub(super) fn enforce_value(
        &mut self,
        env: &Env,
        target: &Node,
        scope: Option<&crate::view::View>,
        value: &mut Value,
        ty: &Type,
        name: &str,
    ) -> Result<()> {
        if let Type::Arrow(..) = ty {
            return self.check_arrow(env, target, value, ty, name);
        }
        if let Type::Both(left, right) = ty
            && structural(ty)
        {
            self.enforce_value(env, target, scope, value, left, name)?;
            return self.enforce_value(env, target, scope, value, right, name);
        }
        if let Type::Either(left, right) = ty
            && structural(ty)
        {
            let mut attempt = value.clone();
            let mark = self.next_check;
            match self.enforce_value(env, target, scope, &mut attempt, left, name) {
                Ok(()) => {
                    *value = attempt;
                    return Ok(());
                }
                Err(e) if matches!(e.code, "T001" | "T002" | "M003") => {
                    self.evidence.checks.undo(mark);
                    let result = self.enforce_value(env, target, scope, value, right, name);
                    return match result {
                        Err(other) if e.code == "T002" && other.code == "T001" => Err(e),
                        r => r,
                    };
                }
                Err(e) => return Err(e),
            }
        }
        if matches!(ty, Type::Primitive("Type"))
            && matches!(value, Value::Record(_) | Value::Tuple(_))
        {
            let ty = self.as_type(env, target, value.clone())?;
            let ty = ty.bounded().map_err(|f| self.fault(env, target, f))?;
            *value = Value::Type(ty.into());
        }
        if let Type::Tuple(types) = ty {
            let Value::Tuple(items) = value else {
                return Err(self.error(
                    env,
                    target,
                    "T001",
                    format!("{name} needs a tuple, got {}", value.kind()),
                ));
            };
            if types.len() != items.len() {
                return Err(self.error(
                    env,
                    target,
                    "T001",
                    format!(
                        "{name} needs {} tuple entries, got {}",
                        types.len(),
                        items.len()
                    ),
                ));
            }
            for (i, (v, t)) in items.iter_mut().zip(types.iter()).enumerate() {
                self.enforce_value(env, target, scope, v, t, &format!("{name}[{i}]"))?;
            }
            return Ok(());
        }
        if let Type::Product(fields) = ty {
            for (key, field) in fields.iter() {
                let label = format!("{name}::{key}");
                if let Value::Record(record) = value {
                    let item = record.get_mut(key).ok_or_else(|| {
                        self.error(
                            env,
                            target,
                            "T001",
                            format!("{name} is missing required field {key}"),
                        )
                    })?;
                    self.enforce_value(env, target, scope, item, field, &label)?;
                } else if matches!(
                    value,
                    Value::Module(_)
                        | Value::Projection(..)
                        | Value::Namespace(_)
                        | Value::Native(ebo_modules::standard::Native::Namespace(_))
                ) || (key == "apply" && super::neural::callable(value))
                {
                    let mut member =
                        self.member(env, target, value.clone(), key)
                            .map_err(|mut e| {
                                e.notes
                                    .push(format!("checking required public member {label}"));
                                e
                            })?;
                    self.enforce_value(env, target, scope, &mut member, field, &label)?;
                } else {
                    return Err(self.error(
                        env,
                        target,
                        "T001",
                        format!("{name} requires public field {key}, got {}", value.kind()),
                    ));
                }
            }
            return Ok(());
        }
        if let (Value::Residual(e), Type::Primitive(p)) = (&*value, ty)
            && let Some(d) = crate::exact::Domain::named(p)
        {
            *value = Value::Residual(
                crate::exact::Expr::new(
                    crate::exact::Op::Typed(d),
                    vec![e.clone()],
                    self.site(env, target),
                )
                .map_err(|err| self.math_error(env, target, err))?,
            );
            return Ok(());
        }
        let check = ty
            .check(
                scope,
                value.as_ground().as_ref(),
                match (&value, ty) {
                    (Value::Float(v), Type::Primitive("Float32" | "Float64"))
                        if v.precision() == crate::tensor::Precision::Float32 =>
                    {
                        "Float32"
                    }
                    (Value::Float(_), Type::Primitive("Float32" | "Float64")) => "Float64",
                    (Value::Tracked(v), Type::Primitive("Float32" | "Float64"))
                        if v.layout().rank() == 0 =>
                    {
                        if v.layout().p == crate::tensor::Precision::Float32 {
                            "Float32"
                        } else {
                            "Float64"
                        }
                    }
                    _ => value.kind(),
                },
                name,
                self.site(env, target),
            )
            .map_err(|f| self.fault(env, target, f))?;
        if check.status != Status::Established {
            let code = if check.status == Status::Refuted {
                "T001"
            } else {
                "T002"
            };
            let mut problem = self.error(
                env,
                target,
                code,
                format!(
                    "{name} requires {ty}, got {} ({})",
                    check.value, check.reason
                ),
            );
            if let Some(s) = check.snapshot {
                problem.notes.push(s)
            }
            if let Some(t) = check.evidence {
                for (i, f) in t.steps() {
                    let [s, p, o] = &f.triple;
                    problem
                        .notes
                        .push(format!("#{i} {} {} {}", s.text(), p.text(), o.text()));
                }
            }
            return Err(problem);
        }
        self.checked(check);
        Ok(())
    }
}
fn structural(ty: &Type) -> bool {
    match ty {
        Type::Both(a, b) | Type::Either(a, b) => structural(a) || structural(b),
        Type::Product(_) | Type::Arrow(..) | Type::Tuple(_) => true,
        _ => false,
    }
}
