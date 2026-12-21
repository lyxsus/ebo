use super::{Atom, Domain, Engine, Env, Expr, Op, Value};
use crate::types::{Check, Status};
use rdfx_modules::Result;
use rdfx_syntax::{Kind, Node};

impl Engine<'_> {
    pub(in crate::program) fn matrix_contract(
        &mut self,
        env: &Env,
        target: &Node,
        value: &mut Value,
        name: &str,
    ) -> Result<bool> {
        if target.kind() != Kind::Call
            || target.first_child().is_none_or(|x| {
                x.kind() != Kind::Reference || x.first_token().unwrap().text() != "Matrix"
            })
            || env.locals.contains_key("Matrix")
            || self
                .program
                .module(self.module_of(env.instance))
                .locals
                .contains_key("Matrix")
        {
            return Ok(false);
        }
        let args = target.children().skip(1).collect::<Vec<_>>();
        if args.len() != 3
            || !matches!(
                self.domain_arg(env, &args[0])?,
                Value::Exact(Atom::Domain(Domain::Rational))
            )
        {
            return Err(self.error(
                env,
                target,
                "T003",
                "expected Matrix(Rational, rows, columns)",
            ));
        }
        let Value::Exact(Atom::Matrix(matrix)) = value else {
            return Err(self.error(env, target, "T001", "expected a matrix"));
        };
        let mut axis = |arg: &Node| {
            let Value::List(keys) = self.eval(env, arg)? else {
                return Err(self.error(env, arg, "T001", "axis keys must be a list"));
            };
            keys.iter()
                .map(|v| {
                    v.as_ground().ok_or_else(|| {
                        self.error(env, arg, "T001", "an axis key must be an RDF term")
                    })
                })
                .collect::<Result<Vec<_>>>()
        };
        let (rows, cols) = (axis(&args[1])?, axis(&args[2])?);
        std::rc::Rc::make_mut(matrix)
            .label(rows, cols)
            .map_err(|e| self.error(env, target, "T001", e.message))?;
        let check = Check {
            site: self.site(env, target),
            variable: name.to_owned(),
            value: format!("{} × {} matrix", matrix.rows.len(), matrix.columns),
            expected: target.text().to_string(),
            snapshot: None,
            status: Status::Established,
            reason: "exact rational entries and distinct, ordered axis keys agree".into(),
            evidence: None,
        };
        self.evidence
            .checks
            .insert(self.next_check, std::rc::Rc::new(check));
        self.next_check += 1;
        Ok(true)
    }

    // An unused parameter does not erase its caller's proof obligation.
    pub(in crate::program) fn preserve_contracts(
        &self,
        env: &Env,
        body: &Node,
        mut value: Value,
    ) -> Result<Value> {
        for param in env.locals.values() {
            let Value::Residual(x) = param else { continue };
            let Op::Typed(d) = x.op() else { continue };
            if matches!(&value,Value::Residual(out) if out.always_demands(x)) {
                continue;
            }
            let check = Expr::new(
                Op::In,
                vec![x.args()[0].clone(), Expr::constant(Atom::Domain(*d))],
                x.site(),
            )
            .map_err(|e| self.math_error(env, body, e))?;
            value = self.math_op(env, body, Op::Require, &[Value::Residual(check), value])?;
        }
        Ok(value)
    }
}
