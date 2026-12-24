//! Closed annotation and literal fragments can be checked before evaluating
//! a program. Leave calls, dynamic lookups and graph membership to the engine.
use super::{Checker, Params, UNKNOWN, operator, ungroup};
use crate::{
    Ground,
    types::{Status, Type},
};
use ebo_data::Dataset;
use ebo_modules::{KindOfBinding, ModuleId};
use ebo_syntax::{Kind, Node};
use std::collections::HashMap;

pub(super) type Expression<'a> = (ModuleId, &'a Node, &'a Params);

impl Checker<'_> {
    fn static_type(&self, (m, n, args): Expression<'_>, fuel: &mut usize) -> Option<Type> {
        *fuel = fuel.checked_sub(1)?;
        let n = ungroup(n.clone());
        if let Some(name) = self.primitive(m, &n, args) {
            return Some(Type::Primitive(name));
        }
        if let Some(i) = self.fixed(m, &n, args) {
            return Type::named(i).ok();
        }
        match n.kind() {
            Kind::Reference => {
                let t = n.first_token()?;
                if args.contains_key(ebo_syntax::first_part(t.text())) {
                    return None;
                }
                let b = self.program.binding(self.resolve(m, t.text())?);
                if b.kind != KindOfBinding::Value {
                    return None;
                }
                let body = ungroup(b.body()?);
                let empty = Params::new();
                // In an ordinary value position, a single bare name such
                // as Int still denotes an RDF name. Type supplies context.
                if body.kind() != Kind::Binary
                    && !b
                        .annotation()
                        .is_some_and(|a| self.declared(b.owner, &a, &empty) == "Type")
                {
                    return self
                        .fixed(b.owner, &body, &empty)
                        .and_then(|i| Type::named(i).ok());
                }
                self.static_type((b.owner, &body, &empty), fuel)
            }
            Kind::Binary => {
                let op = operator(&n);
                if !matches!(op.kind(), Kind::Amp | Kind::Pipe) {
                    return None;
                }
                let a = self.static_type((m, &n.first_child()?, args), fuel)?.into();
                let b = self.static_type((m, &n.last_child()?, args), fuel)?.into();
                Some(if op.kind() == Kind::Amp {
                    Type::Both(a, b)
                } else {
                    Type::Either(a, b)
                })
            }
            _ => None,
        }
    }

    fn literal(&self, (m, n, args): Expression<'_>) -> Option<Ground> {
        let n = ungroup(n.clone());
        if n.kind() != Kind::Literal || n.first_token()?.kind() == Kind::ByteLiteral {
            return None;
        }
        let mut names = HashMap::new();
        for reference in n.children() {
            names.insert(reference.text_range(), self.fixed(m, &reference, args)?);
        }
        Dataset::constant(&n, names).ok().map(Into::into)
    }

    pub(super) fn compare(
        &mut self,
        declaration: Expression<'_>,
        value: Expression<'_>,
        name: &str,
        argument: bool,
    ) {
        let (owner, ann, parameters) = declaration;
        let (caller, expr, args) = value;
        let ty = self.annotation(owner, ann, parameters);
        let expected = self.declared(owner, ann, parameters);
        let actual = self.kind(caller, expr, args);
        if ty.kind() == Kind::Tuple
            && let Some(items) = self.static_tuple(caller, expr)
        {
            if items.len() != ty.children().count() {
                return self.diagnostic(
                    caller,
                    expr,
                    "T001",
                    format!(
                        "{name} needs {} tuple entries, got {}",
                        ty.children().count(),
                        items.len()
                    ),
                );
            }
            for (i, (item, (m, v))) in ty.children().zip(items).enumerate() {
                if let Some(expected) = self.primitive(owner, &item, parameters) {
                    let actual = self.kind(m, &v, args);
                    self.compare_kinds(m, &v, actual, expected, &format!("{name}[{i}]"))
                }
            }
            return;
        }
        if let Some(required) = self.record_fields(owner, &ty)
            && let Some(fields) = self.record_fields(caller, expr)
        {
            self.compare_fields(required, fields, caller, expr, name, 0);
            return;
        }
        if let Some(contract @ (Type::Product(_) | Type::Arrow(..) | Type::Both(..))) =
            crate::capability::simple_type(self.program, owner, &ty, &mut 96)
            && let Ok(receiver) = self.program.resolve_expr(caller, expr)
            && matches!(
                receiver,
                ebo_modules::Target::Module(_)
                    | ebo_modules::Target::Record(..)
                    | ebo_modules::Target::Projection(..)
                    | ebo_modules::Target::Declaration(_)
            )
        {
            self.check_members(caller, expr, receiver, &contract, name);
            if matches!(contract, Type::Product(_) | Type::Arrow(..)) {
                return;
            }
        }
        let (m, n) = if argument {
            (caller, expr)
        } else {
            (owner, &ty)
        };
        if let Some(dtype) = self.dense_type(owner, &ty, parameters) {
            if matches!(actual, "Relationship" | "Pattern") && dtype.to_string() != "Bool" {
                return self.diagnostic(
                    m,
                    n,
                    "T001",
                    "relationship incidence requires Bool cells".into(),
                );
            }
            if matches!(actual, "Relationship" | "Pattern" | "FeatureCells")
                && ty.children().count() != 3
            {
                return self.diagnostic(
                    m,
                    n,
                    "T001",
                    "feature and incidence tensors require two keyed axes".into(),
                );
            }
            if crate::program::features::optional(&ty)
                && matches!(actual, "List" | "Int" | "String" | "Bool")
            {
                return self.diagnostic(
                    m,
                    n,
                    "T001",
                    "optional cells require a graph projection or a keyed feature table".into(),
                );
            }
            match crate::program::binary::static_tensor(dtype, &ty, expr) {
                Some(Ok(_)) => (),
                Some(Err(message)) => self.diagnostic(m, n, "T001", format!("{name}: {message}")),
                None => self.report.deferred.push((
                    super::site(m, n),
                    format!("{name} needs a runtime tensor shape and dtype check"),
                )),
            }
            return;
        }
        if (expected == UNKNOWN || actual == "Term")
            && let Some(v) = self.literal(value)
            && let Some(t) = self.static_type((owner, &ty, parameters), &mut 48)
            && let Ok(c) = t.check(None, Some(&v), "RDF term", name, String::new())
        {
            match c.status {
                Status::Established => return,
                Status::Refuted => {
                    return self.diagnostic(
                        m,
                        n,
                        "T001",
                        format!("{name} requires {t}, got {}", v.text()),
                    );
                }
                Status::Unknown => (),
            }
        }
        self.compare_kinds(m, n, actual, expected, name);
    }
}
