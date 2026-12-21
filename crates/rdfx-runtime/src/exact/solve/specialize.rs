//! Propagate direct ground equalities before choosing a solver. The reduced
//! problem and its answers share the same slot names. The full original
//! conjunction remains the authority for replay.
use super::{
    Atom, BTreeMap, Budget, Domain, Expr, Op, Result, Solution, exhausted, membership, split,
    unsupported,
};

pub(super) fn specialize(mut goal: Expr, out: &mut Solution, budget: &mut Budget) -> Result<Expr> {
    loop {
        let slots = goal.variables();
        if slots.len() > 128 {
            return Err(exhausted("more than 128 logical variables"));
        }
        if slots.len() < 2 {
            return Ok(goal);
        }
        let mut terms = vec![];
        split(&goal, &mut terms);
        // Finite fields have a different equality. Explicit finite domains
        // have their own search order and witness budget.
        if terms.iter().any(|t|matches!(membership(t),Some((_,a)) if !matches!(a,Atom::Domain(Domain::Int|Domain::Rational|Domain::Real|Domain::Complex)))){
            return Ok(goal);
        }
        let mut known = BTreeMap::new();
        for term in &terms {
            if term.op() != &Op::Eq {
                continue;
            }
            for (i, j) in [(0, 1), (1, 0)] {
                if let Some(slot) = term.args()[i].var()
                    && let Some(Atom::Num(_)) = term.args()[j].value()
                {
                    known
                        .entry(slot.to_string())
                        .or_insert_with(|| term.args()[j].clone());
                }
            }
        }
        if known.is_empty() {
            return Ok(goal);
        }
        budget.spend(known.len())?;
        for (name, v) in &known {
            out.steps
                .push(format!("substitute {name} = {v} in every conjunct"));
            out.fixed.insert(name.clone(), v.value().unwrap().clone());
        }
        let mut remaining = Vec::new();
        for term in terms {
            let reduced = term.replace(&known)?.fold()?;
            match reduced.value() {
                Some(Atom::Bool(true)) => (),
                Some(Atom::Bool(false)) => return Ok(reduced),
                _ => remaining.push(reduced),
            }
        }
        let mut it = remaining.into_iter();
        let Some(first) = it.next() else {
            if slots.len() != known.len() {
                return Err(unsupported("a free coordinate disappeared under a choice"));
            }
            return Ok(Expr::constant(Atom::Bool(true)));
        };
        let reduced = it.try_fold(first, |a, b| Expr::new(Op::And, vec![a, b], goal.site()))?;
        if reduced.variables().len() + known.len() != slots.len() {
            return Err(unsupported("a free coordinate disappeared under a choice"));
        }
        goal = reduced;
    }
}
