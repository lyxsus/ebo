use super::{Family, Solution, Status};
use crate::exact::{
    Atom, Budget, Domain, Expr, Number, One, Op, Result, Zero, checked, linear, unsupported,
};
use num_traits::Signed;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    pub domain: Domain,
    /// The Boolean is true for an inclusive endpoint.
    pub lower: Option<(Number, bool)>,
    pub upper: Option<(Number, bool)>,
    pub excluded: BTreeSet<Number>,
}

impl Interval {
    pub(crate) fn new(domain: Domain) -> Self {
        Self {
            domain,
            lower: None,
            upper: None,
            excluded: BTreeSet::new(),
        }
    }
    pub(crate) fn intersect(&mut self, op: &Op, q: Number) {
        match op {
            Op::Eq => {
                self.intersect(&Op::Ge, q.clone());
                self.intersect(&Op::Le, q)
            }
            Op::Ne => {
                self.excluded.insert(q);
            }
            _ => {
                let lower = matches!(op, Op::Gt | Op::Ge);
                let mut closed = matches!(op, Op::Le | Op::Ge);
                let mut bound = q;
                if self.domain == Domain::Int {
                    bound = match op {
                        Op::Gt => bound.floor() + Number::one(),
                        Op::Ge => bound.ceil(),
                        Op::Lt => bound.ceil() - Number::one(),
                        Op::Le => bound.floor(),
                        _ => unreachable!(),
                    };
                    closed = true;
                }
                let endpoint = if lower {
                    &mut self.lower
                } else {
                    &mut self.upper
                };
                if endpoint.as_ref().is_none_or(|(v, inclusive)| {
                    (lower && bound > *v)
                        || (!lower && bound < *v)
                        || (bound == *v && !closed && *inclusive)
                }) {
                    *endpoint = Some((bound, closed));
                }
            }
        }
    }
    fn within(&self, q: &Number) -> bool {
        (self.domain != Domain::Int || q.is_integer())
            && self
                .lower
                .as_ref()
                .is_none_or(|(x, closed)| q > x || (*closed && q == x))
            && self
                .upper
                .as_ref()
                .is_none_or(|(x, closed)| q < x || (*closed && q == x))
    }
    pub(crate) fn allows(&self, q: &Number) -> bool {
        self.within(q) && !self.excluded.contains(q)
    }
    pub(crate) fn normalize(&mut self) {
        self.excluded = std::mem::take(&mut self.excluded)
            .into_iter()
            .filter(|q| self.within(q))
            .collect();
        for (boundary, delta) in [
            (&mut self.lower, Number::one()),
            (&mut self.upper, -Number::one()),
        ] {
            if let Some((v, inclusive)) = boundary {
                while self.excluded.remove(v) {
                    if self.domain == Domain::Int {
                        *v += &delta
                    } else {
                        *inclusive = false;
                        break;
                    }
                }
            }
        }
    }
    pub(crate) fn empty(&self) -> bool {
        matches!((&self.lower,&self.upper),(Some((x,l)),Some((y,r))) if x>y || (x==y&&(!l||!r||self.excluded.contains(x))))
    }
    pub(crate) fn unique(&self) -> Option<Number> {
        match (&self.lower, &self.upper) {
            (Some((x, true)), Some((y, true))) if x == y && self.allows(x) => Some(x.clone()),
            _ => None,
        }
    }
    pub fn describe(&self, var: &str) -> String {
        let mut parts = vec![];
        if let Some((v, c)) = &self.lower {
            parts.push(format!("{var} {} {v}", if *c { ">=" } else { ">" }))
        }
        if let Some((v, c)) = &self.upper {
            parts.push(format!("{var} {} {v}", if *c { "<=" } else { "<" }))
        }
        for q in &self.excluded {
            parts.push(format!("{var} != {q}"))
        }
        if parts.is_empty() {
            format!("{var} in {}", self.domain)
        } else {
            parts.join(" & ")
        }
    }
    pub(crate) fn choose(&self) -> Result<Number> {
        if self.allows(&Number::zero()) {
            return Ok(Number::zero());
        }
        if let Some(q) = self.unique() {
            return Ok(q);
        }
        let (mut q, step) = match (&self.lower, &self.upper) {
            (Some((lo, _)), Some((hi, _))) if self.domain != Domain::Int => {
                let step = checked((hi - lo) / super::integer(self.excluded.len() + 2))?;
                (lo + &step, step)
            }
            (Some((lo, _)), _) => (lo.clone(), Number::one()),
            (_, Some((hi, _))) => (hi.clone(), -Number::one()),
            _ => (Number::one(), Number::one()),
        };
        for _ in 0..=self.excluded.len() + 1 {
            if self.allows(&q) {
                return checked(q);
            }
            q = checked(q + &step)?;
        }
        Err(unsupported("cannot select a witness from the interval"))
    }

    /// Intersect one comparison. A constant false guard makes the range empty.
    pub(crate) fn restrict(&mut self, term: &Expr, var: &str) -> Result<()> {
        let mut neg = false;
        let mut atom = term;
        while atom.op() == &Op::Not {
            neg = !neg;
            atom = &atom.args()[0];
        }
        if let Some(Atom::Bool(b)) = atom.value() {
            if *b == neg {
                self.impossible()
            }
            return Ok(());
        }
        let mut op = atom
            .op()
            .negated()
            .ok_or_else(|| unsupported("expected an affine comparison"))?;
        if !neg {
            op = atom.op().clone()
        }
        let row = linear::difference(atom, &[var.into()])?;
        let (a, b) = (&row[0], &row[1]);
        if a.is_zero() {
            let valid = match op {
                Op::Eq => b.is_zero(),
                Op::Ne => !b.is_zero(),
                Op::Lt => b.is_negative(),
                Op::Le => !b.is_positive(),
                Op::Gt => b.is_positive(),
                Op::Ge => !b.is_negative(),
                _ => unreachable!(),
            };
            if !valid {
                self.impossible()
            }
        } else {
            if a.is_negative() {
                op = op.reversed()
            }
            self.intersect(&op, checked(-b / a)?)
        }
        Ok(())
    }
    fn impossible(&mut self) {
        self.intersect(&Op::Gt, Number::zero());
        self.intersect(&Op::Lt, Number::zero());
    }
    pub(super) fn solve(
        mut self,
        terms: &[&Expr],
        var: &str,
        out: &mut Solution,
        budget: &mut Budget,
        first: bool,
    ) -> Result<()> {
        for term in terms {
            budget.spend(1)?;
            self.restrict(term, var)?;
            out.steps
                .push(format!("intersect {term} → {}", self.describe(var)));
        }
        self.normalize();
        if self.empty() {
            out.status = Status::Empty;
            out.steps
                .push("no point satisfies the combined bounds".into());
        } else if let Some(q) = self.unique() {
            out.status = Status::Unique;
            out.answers.push([(var.into(), Atom::Num(q))].into());
        } else if first {
            out.status = Status::Witness;
            out.answers
                .push([(var.into(), Atom::Num(self.choose()?))].into());
        } else {
            out.status = Status::Family;
            out.family = Some(Family::Interval {
                variable: var.into(),
                interval: self,
            });
        }
        Ok(())
    }
}
