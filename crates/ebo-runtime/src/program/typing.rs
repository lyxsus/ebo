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
        let t = item.first_token()?;
        if item.kind() == Kind::Reference
            && t.kind() == Kind::Name
            && !env.locals.contains_key(t.text())
            && !self
                .program
                .module(self.module_of(env.instance))
                .locals
                .contains_key(t.text())
        {
            Type::primitive(t.text())
        } else {
            None
        }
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
            self.type_expr(env, expr).map(Value::Type)
        } else {
            self.eval(env, expr)
        }
    }

    fn lower_type(&mut self, env: &Env, node: &Node) -> Result<Type> {
        match node.kind() {
            Kind::Group => return self.type_expr(env, &node.first_child().unwrap()),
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
                let a = self.type_expr(env, &node.first_child().unwrap())?.into();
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
            }
            Kind::Call | Kind::Lookup => (),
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
        self.as_type(env, node, value)
    }

    pub(super) fn as_type(&self, env: &Env, node: &Node, value: Value) -> Result<Type> {
        match value {
            Value::Type(t) => Ok(t),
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
            && expr.first_child().is_some_and(|h| {
                h.kind() == Kind::Reference && h.first_token().unwrap().text() == "at"
            })
            && !env.locals.contains_key("at")
            && !self
                .program
                .module(self.module_of(env.instance))
                .locals
                .contains_key("at")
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
        if let (Value::Residual(e), Type::Primitive(p)) = (&*value, &ty)
            && let Some(d) = crate::exact::Domain::named(p)
        {
            *value = Value::Residual(
                crate::exact::Expr::new(
                    crate::exact::Op::Typed(d),
                    vec![e.clone()],
                    self.site(env, &target),
                )
                .map_err(|err| self.math_error(env, &target, err))?,
            );
            return Ok(());
        }
        let check = ty
            .check(
                scope.as_deref(),
                value.as_ground().as_ref(),
                value.kind(),
                name,
                self.site(env, &target),
            )
            .map_err(|f| self.fault(env, &target, f))?;
        if check.status != Status::Established {
            let code = if check.status == Status::Refuted {
                "T001"
            } else {
                "T002"
            };
            let mut problem = self.error(
                env,
                &target,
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
        self.evidence
            .checks
            .insert(self.next_check, std::rc::Rc::new(check));
        self.next_check += 1;
        Ok(())
    }
}
