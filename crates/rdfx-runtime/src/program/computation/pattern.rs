//! A purely logical pattern names the public ports of one conjunction.
//! There are no graph reads, hidden witnesses or implicit projections.
use super::{Args, Engine, Env, Expr, Op, Value};
use rdfx_modules::Result;
use rdfx_syntax::{Kind, Node};
use std::collections::BTreeMap;

impl Engine<'_> {
    pub(super) fn substitution(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        let n = &args.positional[0];
        let source = self.eval(env, n)?;
        if let Value::Description(d) = source {
            let mut replacements = BTreeMap::new();
            for (label, arg) in &args.named {
                let term = self.eval(env, arg)?;
                replacements.insert(format!("?{label}"), self.expression_value(env, arg, &term)?);
            }
            return d
                .substitute(&replacements)
                .map(|v| Value::Description(v.into()))
                .map_err(|e| self.error(env, node, "X001", e));
        }
        let goal = match &source {
            Value::Solution(s) => s.goal.clone(),
            v => self.expression_value(env, n, v)?,
        };
        let slots = goal.variables();
        let mut replacements = BTreeMap::new();
        for (label, arg) in &args.named {
            let name = format!("?{label}");
            if !slots.contains(&name) {
                return Err(self.error(
                    env,
                    arg,
                    "K001",
                    format!("unused binding {name} in {goal}"),
                ));
            }
            let term = self.eval(env, arg)?;
            replacements.insert(name, self.expression_value(env, arg, &term)?);
        }
        let replaced = goal
            .replace(&replacements)
            .map_err(|e| self.math_error(env, node, e))?;
        Ok(Value::from_expr(replaced))
    }

    pub(in crate::program) fn constraint_pattern(
        &mut self,
        env: &Env,
        node: &Node,
    ) -> Result<Value> {
        if node.children().any(|n| n.kind() == Kind::Fact) {
            return Err(self.error(
                env,
                node,
                "K003",
                "mixed graph and arithmetic bodies need an explicit boundary",
            ));
        }
        let mut terms = node.children().filter(|n| n.kind() != Kind::Output);
        let first = terms.next().unwrap();
        let mut body = self.suspend(env, &first)?;
        for term in terms {
            let next = self.branch(env, &term)?;
            body = self.math_op(env, &term, Op::And, &[body, next])?;
        }
        let expr = self.expression_value(env, node, &body)?;
        let mut slots = expr.variables();
        let mut contracts = BTreeMap::new();
        for output in node.children().filter(|n| n.kind() == Kind::Output) {
            let name = output.first_token().unwrap().text().to_owned();
            if !slots.remove(&name) {
                return Err(self.error(env, &output, "R005", format!("unbound output {name}")));
            }
            if let Some(annotation) = output.first_child() {
                let mut value = Value::Residual(Expr::variable(&name, self.site(env, &output)));
                self.enforce(env, &annotation, &mut value, &name)?;
                let Value::Residual(x) = value else {
                    unreachable!()
                };
                if !matches!(x.op(), Op::Typed(_)) {
                    return Err(self.error(
                        env,
                        &annotation,
                        "K003",
                        "only scalar contracts are available on constraint ports",
                    ));
                }
                contracts.insert(name, x);
            }
        }
        if let Some(hidden) = slots.first() {
            return Err(self.error(
                env,
                node,
                "K003",
                format!("expose {hidden} in the signature of this constraint"),
            ));
        }
        let body = expr
            .replace(&contracts)
            .map_err(|e| self.math_error(env, node, e))?;
        Ok(Value::from_expr(body))
    }
}
