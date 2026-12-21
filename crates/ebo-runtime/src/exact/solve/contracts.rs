//! Lower strict contracts on free slots to explicit constraints. Never
//! hoist an obligation through a choice. All assignments are replayed against
//! the expression with its original checks still in place.
use super::{Atom, Domain, Expr, Op, Result, Solution};
use crate::exact::{integer, unsupported};
use std::collections::BTreeMap;

pub(super) fn lower(goal: &Expr, out: &mut Solution) -> Result<Expr> {
    if !goal
        .nodes()
        .iter()
        .any(|t| matches!(t.op(), Op::Typed(_) | Op::Require))
    {
        return Ok(goal.clone());
    }
    let mut obligations = Vec::new();
    let mut memo = BTreeMap::new();
    let body = visit(goal, &mut obligations, &mut memo)?;
    let mut checked = body;
    for requirement in obligations.into_iter().rev() {
        out.steps
            .push(format!("require {requirement} at {}", requirement.site()));
        checked = Expr::new(Op::And, vec![requirement, checked], goal.site())?;
    }
    Ok(checked)
}

fn visit(e: &Expr, obligations: &mut Vec<Expr>, memo: &mut BTreeMap<usize, Expr>) -> Result<Expr> {
    if let Some(v) = memo.get(&e.id()) {
        return Ok(v.clone());
    }
    // The branch may not be taken. An exhaustive evaluation can check its
    // local obligations when reached. Never strengthen the entire goal.
    if matches!(e.op(), Op::Or | Op::If | Op::Implies | Op::Not) {
        return Ok(e.clone());
    }
    let result = match e.op() {
        Op::Typed(d) => {
            let x = &e.args()[0];
            let bare = visit(x, obligations, memo)?;
            if x.var().is_some() {
                obligations.push(Expr::new(
                    Op::In,
                    vec![bare.clone(), Expr::constant(Atom::Domain(*d))],
                    e.site(),
                )?);
            } else if !guaranteed(x, *d) {
                return Err(unsupported(format!(
                    "cannot discharge result type {x} in {d}"
                )));
            }
            bare
        }
        Op::Require => {
            let condition = visit(&e.args()[0], obligations, memo)?;
            obligations.push(condition);
            visit(&e.args()[1], obligations, memo)?
        }
        _ => e.rebuild(
            e.args()
                .iter()
                .map(|a| visit(a, obligations, memo))
                .collect::<Result<_>>()?,
        )?,
    };
    memo.insert(e.id(), result.clone());
    Ok(result)
}

// Deliberately small closure rules. For example, division need not preserve
// integrality even when the arguments are both integers.
fn guaranteed(e: &Expr, d: Domain) -> bool {
    match e.op() {
        Op::Value(a) => d.contains(a),
        Op::Typed(a) => *a == d || (*a == Domain::Int && d == Domain::Rational),
        Op::Require => guaranteed(&e.args()[1], d),
        Op::Eq
        | Op::Ne
        | Op::Ge
        | Op::Gt
        | Op::Le
        | Op::Lt
        | Op::In
        | Op::And
        | Op::Or
        | Op::Not
        | Op::Implies => d == Domain::Bool,
        Op::Add | Op::Sub | Op::Mul | Op::Neg | Op::Pos | Op::Div
            if matches!(d, Domain::Int | Domain::Rational) =>
        {
            (e.op() != &Op::Div || d == Domain::Rational)
                && e.args().iter().all(|a| guaranteed(a, d))
        }
        Op::Pow if matches!(d, Domain::Int | Domain::Rational) => {
            guaranteed(&e.args()[0], d)
                && matches!(e.args()[1].value(),Some(Atom::Num(n)) if n.is_integer()&&n>&integer(0))
        }
        _ => false,
    }
}
