//! Solver dispatch is based on the residual expression, never on the name
//! of the program or requested output. An incomplete solver retains its goal.
mod contracts;
mod enumerate;
mod interval;
mod specialize;

use super::{
    Atom, BigInt, Budget, Domain, Elimination, Error, Expr, Failure, LinearFamily, Op, Result,
    exhausted, integer, invalid, linear, polynomial::Difference, sets, unsupported,
};
pub use interval::Interval;
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_BUDGET: usize = 65_536;
pub const MAX_BUDGET: usize = 1_048_576;
pub type Answer = BTreeMap<String, Atom>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Witness,
    Unique,
    Finite,
    Family,
    Empty,
    Unsupported,
    Exhausted,
    Undefined,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::Witness => "witness",
            Self::Unique => "unique",
            Self::Finite => "finite",
            Self::Family => "family",
            Self::Empty => "empty",
            Self::Unsupported => "unsupported",
            Self::Exhausted => "exhausted",
            Self::Undefined => "undefined",
        }
    }
    pub fn complete(self) -> bool {
        matches!(
            self,
            Self::Unique | Self::Finite | Self::Family | Self::Empty
        )
    }
    pub fn resolved(self) -> bool {
        self.complete() || self == Self::Witness
    }
}
#[derive(Debug, Clone)]
pub enum Family {
    Interval {
        variable: String,
        interval: Interval,
    },
    Linear(LinearFamily),
}

#[derive(Debug, Clone)]
pub struct Solution {
    pub status: Status,
    pub goal: Expr,
    pub answers: Vec<Answer>,
    /// Ground coordinates removed during specialization, also part of every family.
    pub fixed: Answer,
    pub family: Option<Family>,
    pub steps: Vec<String>,
    pub linear: Option<Elimination>,
    pub spent: usize,
    pub limit: usize,
    pub method: &'static str,
    pub first: bool,
    pub site: String,
}

impl Solution {
    fn push(&mut self, name: &str, value: Atom) {
        self.answers.push([(name.to_owned(), value)].into())
    }
    fn finish(&mut self) {
        self.status = match self.answers.len() {
            0 => Status::Empty,
            _ if self.first => Status::Witness,
            1 => Status::Unique,
            _ => Status::Finite,
        }
    }
    pub fn obstruction(&self) -> Option<Error> {
        let failure = match self.status {
            Status::Unsupported => Failure::Unsupported,
            Status::Exhausted => Failure::Exhausted,
            Status::Undefined => Failure::Undefined,
            _ => return None,
        };
        Some(Error {
            failure,
            message: format!(
                "{} · {}",
                self.goal,
                self.steps.last().map_or("unresolved", String::as_str)
            ),
        })
    }
    /// Re-evaluate a proposed assignment against the retained, unmodified goal.
    pub fn verify(&self, answer: &Answer) -> Result<bool> {
        if self.goal.variables().iter().ne(answer.keys()) {
            return Ok(false);
        }
        let mut terms = vec![];
        split(&self.goal, &mut terms);
        let field = field_of(&terms)?;
        self.goal.evaluate(answer, field)?.boolean()
    }
}

pub(super) fn split<'a>(goal: &'a Expr, out: &mut Vec<&'a Expr>) {
    if goal.op() == &Op::And {
        for x in goal.args() {
            split(x, out)
        }
    } else {
        out.push(goal)
    }
}

fn membership(e: &Expr) -> Option<(&str, &Atom)> {
    if e.op() != &Op::In {
        return None;
    }
    Some((e.args()[0].var()?, e.args()[1].value()?))
}
fn field_of(terms: &[&Expr]) -> Result<Option<u32>> {
    let mut field = None;
    for t in terms {
        if let Some((_, Atom::Domain(Domain::Field(p)))) = membership(t) {
            if field.is_some_and(|q| q != *p) {
                return Err(unsupported("cannot mix field moduli"));
            }
            field = Some(*p)
        }
    }
    Ok(field)
}

impl Expr {
    pub fn solve(&self, limit: usize, first: bool) -> Result<Solution> {
        if limit > MAX_BUDGET {
            return Err(invalid(format!("budget exceeds {MAX_BUDGET}")));
        }
        let mut out = Solution {
            status: Status::Unsupported,
            goal: self.clone(),
            answers: vec![],
            fixed: Answer::new(),
            family: None,
            steps: vec![],
            linear: None,
            spent: 0,
            limit,
            method: "dispatch",
            first,
            site: self.site().into(),
        };
        let mut budget = Budget { left: limit };
        let result = contracts::lower(self, &mut out)
            .and_then(|goal| specialize::specialize(goal, &mut out, &mut budget))
            .and_then(|goal| dispatch(&goal, &mut out, &mut budget));
        out.spent = limit - budget.left;
        if let Err(error) = result {
            out.status = match error.failure {
                Failure::Exhausted => Status::Exhausted,
                Failure::Unsupported => Status::Unsupported,
                Failure::Undefined => Status::Undefined,
                _ => return Err(error),
            };
            out.steps.push(error.message);
            // A partial enumeration can never be used as the complete answer.
            out.answers.clear();
            out.family = None;
            out.linear = None;
        } else {
            if first && out.status == Status::Family {
                let Some(Family::Linear(f)) = &out.family else {
                    return Err(invalid("witness missing in interval"));
                };
                let system = out.linear.as_ref().unwrap();
                let answer = if let Some(var) = &system.vector {
                    [(var.clone(), Atom::Vector(f.origin.clone()))].into()
                } else {
                    system
                        .variables
                        .iter()
                        .cloned()
                        .zip(f.origin.iter().cloned().map(Atom::Num))
                        .collect()
                };
                out.answers.push(answer);
                out.family = None;
            }
            if first && !out.answers.is_empty() {
                out.answers.truncate(1);
                out.status = Status::Witness
            }
            for answer in &mut out.answers {
                answer.extend(out.fixed.clone());
            }
            for answer in &out.answers {
                if !out.verify(answer)? {
                    return Err(invalid("solver binding failed replay"));
                }
            }
            if !out.answers.is_empty() {
                out.steps.push(format!(
                    "replayed {} binding{} against the input",
                    out.answers.len(),
                    if out.answers.len() == 1 { "" } else { "s" }
                ))
            }
        }
        Ok(out)
    }
}

fn dispatch(goal: &Expr, out: &mut Solution, budget: &mut Budget) -> Result<()> {
    let vars = goal.variables();
    if vars.len() > 128 {
        return Err(exhausted("more than 128 logical variables"));
    }
    if budget.left == 0 {
        return Err(exhausted("zero search budget"));
    }
    if vars.is_empty() {
        out.method = "closed";
        budget.spend(1)?;
        if goal.evaluate(&Answer::new(), None)?.boolean()? {
            out.answers.push(Answer::new())
        }
        out.finish();
        out.steps.push("checked the only empty assignment".into());
        return Ok(());
    }
    if let Some(eq) = sets::equation(goal) {
        out.method = "finite fixed points";
        let (var, carrier) = eq?;
        return enumerate::sets(goal, var, carrier, out, budget);
    }
    if linear::matrix(goal, out, budget)? {
        out.method = "rational elimination";
        return Ok(());
    }
    let mut terms = vec![];
    split(goal, &mut terms);
    let field = field_of(&terms)?;
    let mut domains = BTreeMap::new();
    let mut restrictions = vec![];
    let mut finite = BTreeMap::new();
    for term in &terms {
        if let Some((var, d)) = membership(term) {
            match d {
                Atom::Domain(Domain::Bool | Domain::Field(_))
                | Atom::List(_)
                | Atom::Set(_)
                | Atom::Range(..) => {
                    finite.entry(var.to_owned()).or_insert(d.clone());
                }
                Atom::Domain(domain) => {
                    let old = domains.entry(var.to_owned()).or_insert(*domain);
                    *old = (*old).min(*domain);
                }
                _ => return Err(invalid("invalid membership domain")),
            }
        } else {
            if term.op() == &Op::Eq {
                for (var, value) in [(0, 1), (1, 0)] {
                    if let Some(x) = term.args()[var].var()
                        && let Some(
                            v @ (Atom::Bool(_) | Atom::Term(_) | Atom::Vector(_) | Atom::List(_)),
                        ) = term.args()[value].value()
                    {
                        finite
                            .entry(x.into())
                            .or_insert_with(|| Atom::List(vec![v.clone()]));
                    }
                }
            }
            restrictions.push(*term)
        }
    }
    if field.is_some()
        && (!domains.is_empty()
            || finite.len() != vars.len()
            || finite
                .values()
                .any(|v| !matches!(v, Atom::Domain(Domain::Field(_)))))
    {
        return Err(unsupported(
            "finite field search requires one common declared domain",
        ));
    }
    if finite.len() == vars.len() {
        out.method = "finite enumeration";
        return enumerate::cartesian(goal, &finite, field, out, budget);
    }
    let explicit_domains = !finite.is_empty();
    if vars.len() > 1 {
        // Independent bounds constrain the product, but never separate
        // correlations. Replay each complete tuple on the original goal.
        for var in vars
            .iter()
            .filter(|v| domains.get(*v) == Some(&Domain::Int))
        {
            if finite.contains_key(var) {
                continue;
            }
            let mut interval = Interval::new(Domain::Int);
            for t in &restrictions {
                if t.variables().iter().all(|v| v == var)
                    && let Err(e) = interval.restrict(t, var)
                    && e.failure != Failure::Unsupported
                {
                    return Err(e);
                }
            }
            if let (Some((lo, _)), Some((hi, _))) = (interval.lower, interval.upper) {
                finite.insert(var.clone(), Atom::Range(lo.to_integer(), hi.to_integer()));
            }
        }
        if finite.len() == vars.len() {
            out.method = "bounded integer search";
            return enumerate::cartesian(goal, &finite, None, out, budget);
        }
    }
    if explicit_domains {
        return Err(unsupported("mixed finite and open variable domains"));
    }

    let domains: BTreeSet<_> = vars
        .iter()
        .map(|v| domains.get(v).copied().unwrap_or(Domain::Rational))
        .collect();
    if domains.len() != 1 {
        return Err(unsupported(
            "unbounded variables with different arithmetic domains",
        ));
    }
    let domain = *domains.first().unwrap();
    if vars.len() > 1 {
        if !matches!(domain, Domain::Rational | Domain::Int) {
            return Err(unsupported(
                "multivariable systems use rational or integer arithmetic",
            ));
        }
        out.method = "rational elimination";
        return linear::system(
            vars.into_iter().collect(),
            &restrictions,
            out,
            budget,
            domain == Domain::Int,
        );
    }
    let var = vars.first().unwrap();
    let mut scope = Interval::new(domain);
    let mut simple = Vec::new();
    let mut pending = None;
    let mut roots = None;
    for term in &restrictions {
        if domain != Domain::Complex {
            match scope.restrict(term, var) {
                Ok(()) => {
                    simple.push(*term);
                    continue;
                }
                Err(e) if e.failure == Failure::Unsupported => (),
                Err(e) => return Err(e),
            }
        }
        // Guard checking uses only prior conjuncts. A check written after a
        // division cannot retroactively establish that division was defined.
        match polynomial(term, var, &scope, out) {
            Ok(Some(candidates)) if roots.is_none() => roots = Some((*term, candidates)),
            Ok(_) => (),
            Err(e) if e.failure == Failure::Unsupported => pending = Some(e),
            Err(e) => return Err(e),
        }
    }
    let Some(reason) = pending else {
        if let Some((term, roots)) = roots {
            out.method = "polynomial roots";
            budget.spend(1)?;
            out.steps.push(format!(
                "{} exact root candidates in {domain} for {term}",
                roots.len()
            ));
            for v in roots {
                let answer = [(var.clone(), v.clone())].into();
                if goal.evaluate(&answer, None)?.boolean()? {
                    out.push(var, v);
                    if out.first {
                        break;
                    }
                }
            }
            out.finish();
            return Ok(());
        }
        if domain == Domain::Complex {
            return Err(unsupported("complex ordering or infinite complex family"));
        }
        out.method = "affine bounds";
        return Interval::new(domain).solve(&simple, var, out, budget, out.first);
    };
    if domain == Domain::Int
        && let (Some((lo, _)), Some((hi, _))) = (&scope.lower, &scope.upper)
    {
        out.method = "bounded integer search";
        return enumerate::cartesian(
            goal,
            &[(var.clone(), Atom::Range(lo.to_integer(), hi.to_integer()))].into(),
            None,
            out,
            budget,
        );
    }
    Err(reason)
}

/// A zero polynomial imposes no new restriction, but only after every
/// cancelled denominator has been shown to be nonzero in this scope.
fn polynomial(
    term: &Expr,
    var: &str,
    scope: &Interval,
    out: &mut Solution,
) -> Result<Option<Vec<Atom>>> {
    if term.op() != &Op::Eq {
        return Err(unsupported(
            "expected a polynomial equality or affine comparison",
        ));
    }
    let delta = Difference::between(&term.args()[0], &term.args()[1], var)?;
    for (denominator, q) in &delta.nonzero {
        if q.zero() {
            return Err(super::undefined(format!("zero denominator {denominator}")));
        }
        if !q.constant() {
            if q.roots(scope.domain)?.iter().any(|x| match x {
                Atom::Num(n) => scope.allows(n),
                _ => true,
            }) {
                return Err(unsupported(format!(
                    "require {denominator} != 0 before clearing the denominator"
                )));
            }
            out.steps.push(format!(
                "established {denominator} != 0 from preceding bounds"
            ));
        }
    }
    if delta.polynomial.zero() {
        out.steps
            .push(format!("{term} is an identity on the permitted domain"));
        return Ok(None);
    }
    delta.polynomial.roots(scope.domain).map(Some)
}
