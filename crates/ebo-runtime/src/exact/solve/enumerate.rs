use super::{
    Answer, Atom, BTreeMap, BTreeSet, BigInt, Budget, Domain, Expr, Result, Solution, integer,
};
use crate::{
    Ground,
    exact::{exhausted, invalid},
};
use num_traits::ToPrimitive;

enum Choices {
    Explicit(Vec<Atom>),
    Range(BigInt, usize),
}
impl Choices {
    fn from(a: &Atom) -> Result<Self> {
        Ok(match a {
            Atom::Domain(Domain::Bool) => Self::Explicit(vec![Atom::Bool(false), Atom::Bool(true)]),
            Atom::Domain(Domain::Field(p)) => Self::Range(0.into(), *p as usize),
            Atom::List(xs) => {
                let mut seen = BTreeSet::new();
                Self::Explicit(xs.iter().filter(|x| seen.insert(*x)).cloned().collect())
            }
            Atom::Set(xs) => Self::Explicit(xs.iter().cloned().map(Atom::Term).collect()),
            Atom::Range(lo, hi) => {
                let count = if hi < lo {
                    0
                } else {
                    (hi - lo + 1u32).to_usize().unwrap_or(usize::MAX)
                };
                Self::Range(lo.clone(), count)
            }
            _ => return Err(invalid("expected a finite domain")),
        })
    }
    fn len(&self) -> usize {
        match self {
            Self::Explicit(v) => v.len(),
            Self::Range(_, n) => *n,
        }
    }
    fn get(&self, i: usize) -> Atom {
        match self {
            Self::Explicit(v) => v[i].clone(),
            Self::Range(lo, _) => Atom::Num(integer(lo + i)),
        }
    }
}

pub(super) fn cartesian(
    goal: &Expr,
    finite: &BTreeMap<String, Atom>,
    field: Option<u32>,
    out: &mut Solution,
    budget: &mut Budget,
) -> Result<()> {
    let choices = finite
        .iter()
        .map(|(v, d)| Ok((v, Choices::from(d)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut n = 1usize;
    for (_, domain) in &choices {
        n = n.saturating_mul(domain.len())
    }
    out.steps.push(format!(
        "{} distinct variable{} in a finite product of {n} assignment{}",
        choices.len(),
        if choices.len() == 1 { "" } else { "s" },
        if n == 1 { "" } else { "s" }
    ));
    if !out.first && n > budget.left {
        return Err(exhausted(
            "covering the finite product exceeds the remaining budget",
        ));
    }
    let visits = (1 << 24) / goal.nodes().len();
    if n > visits && !out.first {
        return Err(exhausted(
            "finite search exceeds the expression visit limit",
        ));
    }
    let mut visited = 0;
    for mut offset in 0..n {
        if offset >= visits {
            return Err(exhausted(
                "finite search exceeds the expression visit limit",
            ));
        }
        budget.spend(1)?;
        let mut assignment = Answer::new();
        for (var, d) in choices.iter().rev() {
            assignment.insert((*var).clone(), d.get(offset % d.len()));
            offset /= d.len()
        }
        visited += 1;
        if goal.evaluate(&assignment, field)?.boolean()? {
            out.answers.push(assignment);
            if out.first {
                break;
            }
            if out.answers.len().saturating_mul(choices.len()) > 1 << 18 {
                return Err(exhausted("too many result bindings"));
            }
        }
    }
    out.steps.push(format!(
        "examined {visited} assignment{}{}",
        if visited == 1 { "" } else { "s" },
        if visited == n { " (complete)" } else { "" }
    ));
    out.finish();
    Ok(())
}

pub(super) fn sets(
    goal: &Expr,
    var: String,
    carrier: BTreeSet<Ground>,
    out: &mut Solution,
    budget: &mut Budget,
) -> Result<()> {
    let universe = carrier.into_iter().collect::<Vec<_>>();
    out.steps.push(format!(
        "all outputs lie in the {}-term RDF carrier",
        universe.len()
    ));
    let n = 1usize
        .checked_shl(universe.len() as u32)
        .unwrap_or(usize::MAX);
    if !out.first && n > budget.left {
        return Err(exhausted("fixed point powerset exceeds the search budget"));
    }
    let mut visited = 0;
    for mask in 0..n {
        budget.spend(1)?;
        let set = universe
            .iter()
            .take(usize::BITS as usize)
            .enumerate()
            .filter(|(i, _)| mask & (1usize << i) != 0)
            .map(|(_, v)| v.clone())
            .collect();
        let answer = [(var.clone(), Atom::Set(set))].into();
        visited += 1;
        if goal.evaluate(&answer, None)?.boolean()? {
            out.answers.push(answer);
            if out.first {
                break;
            }
            if out.answers.len() * universe.len() > 1 << 18 {
                return Err(exhausted("too many fixed points"));
            }
        }
    }
    out.steps.push(format!("examined {visited} candidate sets"));
    out.finish();
    Ok(())
}
