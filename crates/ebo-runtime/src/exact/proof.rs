//! Check a small class of exact universal laws. A proof token cannot be
//! constructed from an RDF assertion or a list of successful test cases.
use super::{
    Atom, Domain, Expr, Failure, Interval, Number, Op, Result, integer, obligation,
    polynomial::Difference, solve::split, unsupported,
};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Verdict {
    Proven,
    Refuted,
    Inconsistent,
    Unsupported,
    Exhausted,
}
impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Self::Proven => "proven",
            Self::Refuted => "refuted",
            Self::Inconsistent => "inconsistent",
            Self::Unsupported => "unsupported",
            Self::Exhausted => "exhausted",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Claim {
    pub domain: Domain,
    pub binder: String,
    pub body: Expr,
    pub verdict: Verdict,
    pub steps: Vec<String>,
    pub counterexample: Option<Number>,
    pub site: String,
}
#[derive(Clone, Debug)]
pub struct Proof(Rc<Claim>);

#[derive(Clone, Debug)]
pub struct Rule {
    proof: Proof,
    reverse: bool,
}

fn sides(body: &Expr) -> (Option<&Expr>, &Expr) {
    if body.op() == &Op::Implies {
        (Some(&body.args()[0]), &body.args()[1])
    } else {
        (None, body)
    }
}

impl Claim {
    pub(crate) fn check(domain: Domain, binder: String, body: Expr, site: String) -> Self {
        let mut claim = Self {
            domain,
            binder,
            body,
            site,
            verdict: Verdict::Unsupported,
            steps: vec![],
            counterexample: None,
        };
        match claim.check_inner() {
            Ok(v) => claim.verdict = v,
            Err(e) => {
                if e.failure == Failure::Exhausted {
                    claim.verdict = Verdict::Exhausted
                }
                claim.steps.push(e.message);
            }
        }
        claim
    }
    fn refute(&mut self, q: Number, reason: &str) -> Verdict {
        self.steps.push(format!("{} = {q} · {reason}", self.binder));
        self.counterexample = Some(q);
        Verdict::Refuted
    }
    fn check_inner(&mut self) -> Result<Verdict> {
        if !matches!(self.domain, Domain::Int | Domain::Rational) {
            return Err(unsupported(
                "universal arithmetic proofs require Int or Rational",
            ));
        }
        if self.body.variables().iter().any(|v| v != &self.binder) {
            return Err(unsupported("unbound parameters in the proposed law"));
        }
        let (guard, equality) = sides(&self.body);
        let mut scope = Interval::new(self.domain);
        if let Some(guard) = guard {
            let mut terms = vec![];
            split(guard, &mut terms);
            for term in terms {
                scope.restrict(term, &self.binder)?
            }
            scope.normalize();
            if scope.empty() {
                self.steps
                    .push("inconsistent assumptions cannot authorize a rewrite".into());
                return Ok(Verdict::Inconsistent);
            }
            self.steps.push(format!(
                "assumptions are satisfiable at {} = {}",
                self.binder,
                scope.choose()?
            ));
        }
        if let Some(Atom::Bool(b)) = equality.value() {
            if *b {
                self.steps.push("closed Boolean proposition is true".into());
                return Ok(Verdict::Proven);
            }
            return Ok(self.refute(scope.choose()?, "the conclusion is false"));
        }
        if equality.op() != &Op::Eq {
            return Err(unsupported("the conclusion must be an equality"));
        }
        let delta = Difference::between(&equality.args()[0], &equality.args()[1], &self.binder)?;
        for (divisor, poly) in delta.nonzero {
            let zeros = if poly.zero() {
                vec![Atom::Num(scope.choose()?)]
            } else {
                poly.roots(self.domain)?
            };
            for zero in zeros {
                if let Atom::Num(x) = zero
                    && scope.allows(&x)
                {
                    return Ok(
                        self.refute(x, &format!("{divisor} is zero, so division is undefined"))
                    );
                }
            }
            self.steps.push(format!(
                "discharged {divisor} != 0 over the permitted inputs"
            ));
        }
        if delta.polynomial.zero() {
            self.steps.push(
                "both sides normalize to the same polynomial after clearing checked denominators"
                    .into(),
            );
            return Ok(Verdict::Proven);
        }
        // A concrete failing substitution refutes a law. A finite sample
        // never establishes equality on an infinite domain.
        let candidates = std::iter::once(scope.choose()?).chain((-4..=4).map(integer));
        for x in candidates.filter(|x| scope.allows(x)) {
            let bindings = [(self.binder.clone(), Atom::Num(x.clone()))].into();
            if !equality.evaluate(&bindings, None)?.boolean()? {
                return Ok(self.refute(x, "the two sides differ"));
            }
        }
        if scope.unique().is_some() {
            self.steps
                .push("checked the sole input satisfying the guard".into());
            return Ok(Verdict::Proven);
        }
        Err(unsupported(
            "distinct polynomials. No counterexample found inside the guard",
        ))
    }
    pub fn prove(&self) -> Result<Proof> {
        // Replay on the actual scoped expression. Public diagnostic fields
        // on a Claim are never themselves evidence.
        let checked = Self::check(
            self.domain,
            self.binder.clone(),
            self.body.clone(),
            self.site.clone(),
        );
        if checked.verdict != Verdict::Proven {
            return Err(obligation(format!(
                "cannot certify {} law · {}",
                checked.verdict.name(),
                checked.steps.join(". ")
            )));
        }
        Ok(Proof(Rc::new(checked)))
    }
}

impl Proof {
    pub fn claim(&self) -> &Claim {
        &self.0
    }
    pub fn orient(&self, reverse: bool) -> Result<Rule> {
        let (_, eq) = sides(&self.0.body);
        if eq.op() != &Op::Eq
            || !eq.args()[usize::from(reverse)]
                .variables()
                .contains(&self.0.binder)
        {
            return Err(obligation(
                "this direction would introduce an unbound variable or lacks an equation",
            ));
        }
        Ok(Rule {
            proof: self.clone(),
            reverse,
        })
    }
}

impl Rule {
    pub fn proof(&self) -> &Proof {
        &self.proof
    }
    pub fn reverse(&self) -> bool {
        self.reverse
    }
    pub fn apply(&self, target: &Expr) -> Result<Expr> {
        let claim = self.proof.claim();
        let (guard, eq) = sides(&claim.body);
        let i = usize::from(self.reverse);
        let mut bound = None;
        if !matches(&eq.args()[i], target, &claim.binder, &mut bound) {
            return Err(obligation(format!(
                "{target} does not match the oriented input {}",
                eq.args()[i]
            )));
        }
        let x = bound.ok_or_else(|| obligation("rule binder is ungrounded"))?;
        let binding = BTreeMap::from([(claim.binder.clone(), x.clone())]);
        let mut result = eq.args()[1 - i].replace(&binding)?;
        if let Some(g) = guard {
            result = Expr::new(
                Op::Require,
                vec![g.replace(&binding)?, result],
                claim.site.as_str(),
            )?;
        }
        // Preserve membership even when the RHS discards x entirely.
        let in_domain = Expr::new(
            Op::In,
            vec![x, Expr::constant(Atom::Domain(claim.domain))],
            claim.site.as_str(),
        )?;
        Expr::new(Op::Require, vec![in_domain, result], claim.site.as_str())?.fold()
    }
}

fn matches(pattern: &Expr, actual: &Expr, name: &str, value: &mut Option<Expr>) -> bool {
    if pattern.var() == Some(name) {
        if let Some(first) = value {
            return first.same(actual);
        }
        *value = Some(actual.clone());
        return true;
    }
    // Quotation preserves arithmetic syntax in the target. Constants in a
    // law may have been folded when it was checked (for example, -12).
    // Normalize only closed literal positions, never the whole target.
    if let Some(literal) = pattern.value() {
        return actual.variables().is_empty()
            && actual.fold().is_ok_and(|x| x.value() == Some(literal));
    }
    pattern.op() == actual.op()
        && pattern.args().len() == actual.args().len()
        && pattern
            .args()
            .iter()
            .zip(actual.args())
            .all(|(a, b)| matches(a, b, name, value))
}
