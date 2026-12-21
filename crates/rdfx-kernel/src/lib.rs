//! Small positive Horn kernel. The caller fixes the vocabulary, assumptions,
//! admissible rules and goal. A proof supplies only backwards references.
//! No parser, evaluator, RDF vocabulary, host access or proof search.
#![forbid(unsafe_code)]

use std::fmt;

pub const MAX_STEPS: usize = 16_384;
pub const MAX_WIDTH: usize = 256;
pub const MAX_WORK: usize = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Term {
    Constant(u32),
    Slot(u16),
}

/// Relation identity includes arity. Symbols belong to one caller-owned table.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Atom {
    pub relation: u32,
    pub terms: Vec<Term>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Rule {
    pub body: Vec<Atom>,
    pub head: Atom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Assume(u32),
    Apply { rule: u32, inputs: Vec<u32> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    Empty,
    FreeVariable,
    NonGround,
    Assumption(usize),
    Reference(usize),
    UnknownRule(usize),
    Mismatch(usize),
    Unused(usize),
    WrongGoal,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "proof rejected ({self:?})")
    }
}
impl std::error::Error for Error {}

fn charge(work: &mut usize, cost: usize) -> Result<(), Error> {
    *work = work.checked_sub(cost).ok_or(Error::Limit)?;
    Ok(())
}

impl Atom {
    fn validate(&self, work: &mut usize, ground: bool) -> Result<(), Error> {
        if self.terms.len() > MAX_WIDTH {
            return Err(Error::Limit);
        }
        charge(work, 1 + self.terms.len())?;
        for term in &self.terms {
            if let Term::Slot(i) = term {
                if ground {
                    return Err(Error::NonGround);
                }
                if usize::from(*i) >= MAX_WIDTH {
                    return Err(Error::Limit);
                }
            }
        }
        Ok(())
    }
}

impl Rule {
    fn validate(&self, work: &mut usize) -> Result<(), Error> {
        if self.body.len() > MAX_WIDTH {
            return Err(Error::Limit);
        }
        let mut bound = [false; MAX_WIDTH];
        for atom in &self.body {
            atom.validate(work, false)?;
            for term in &atom.terms {
                if let Term::Slot(i) = term {
                    bound[usize::from(*i)] = true;
                }
            }
        }
        self.head.validate(work, false)?;
        if self
            .head
            .terms
            .iter()
            .any(|t| matches!(t, Term::Slot(i) if !bound[usize::from(*i)]))
        {
            return Err(Error::FreeVariable);
        }
        Ok(())
    }
}

/// Reusable, validated theory. Input order gives the stable rule numbers.
/// No derived rule is installed as an axiom during checking.
pub struct Theory<'a>(&'a [Rule]);

impl<'a> Theory<'a> {
    pub fn new(rules: &'a [Rule]) -> Result<Self, Error> {
        if rules.len() > MAX_STEPS {
            return Err(Error::Limit);
        }
        let mut work = MAX_WORK;
        for r in rules {
            r.validate(&mut work)?;
        }
        Ok(Self(rules))
    }

    /// Replay a concrete claim, returning all recomputed step conclusions.
    pub fn check(&self, facts: &[Atom], goal: &Atom, proof: &[Step]) -> Result<Vec<Atom>, Error> {
        self.replay(facts, goal, proof, true)
    }

    /// The claim's slots are distinct rigid symbols during replay. Only the
    /// applied rule's slots bind. Thus every substitution of the claim slots
    /// preserves the derivation, including substitutions that identify them.
    pub fn check_rule(&self, claim: &Rule, proof: &[Step]) -> Result<Vec<Atom>, Error> {
        let mut work = MAX_WORK;
        claim.validate(&mut work)?;
        self.replay(&claim.body, &claim.head, proof, false)
    }

    fn replay(
        &self,
        facts: &[Atom],
        goal: &Atom,
        proof: &[Step],
        ground: bool,
    ) -> Result<Vec<Atom>, Error> {
        if proof.is_empty() {
            return Err(Error::Empty);
        }
        if proof.len() > MAX_STEPS {
            return Err(Error::Limit);
        }
        let mut work = MAX_WORK;
        goal.validate(&mut work, ground)?;
        let mut trace: Vec<Atom> = Vec::with_capacity(proof.len());
        let mut used = vec![false; proof.len()];
        for (i, step) in proof.iter().enumerate() {
            let atom = match step {
                Step::Assume(n) => {
                    let fact = facts.get(*n as usize).ok_or(Error::Assumption(i))?;
                    fact.validate(&mut work, ground)?;
                    fact.clone()
                }
                Step::Apply { rule, inputs } => {
                    let rule = self.0.get(*rule as usize).ok_or(Error::UnknownRule(i))?;
                    if inputs.len() != rule.body.len() {
                        return Err(Error::Mismatch(i));
                    }
                    let mut env = [None; MAX_WIDTH];
                    for (premise, input) in rule.body.iter().zip(inputs) {
                        let n = *input as usize;
                        let row = trace.get(n).ok_or(Error::Reference(i))?;
                        used[n] = true;
                        charge(&mut work, 1 + premise.terms.len())?;
                        if premise.relation != row.relation
                            || premise.terms.len() != row.terms.len()
                        {
                            return Err(Error::Mismatch(i));
                        }
                        for (pattern, actual) in premise.terms.iter().zip(&row.terms) {
                            let expected = match pattern {
                                Term::Slot(slot) => *env[usize::from(*slot)].get_or_insert(*actual),
                                constant => *constant,
                            };
                            if expected != *actual {
                                return Err(Error::Mismatch(i));
                            }
                        }
                    }
                    charge(&mut work, 1 + rule.head.terms.len())?;
                    let terms = rule
                        .head
                        .terms
                        .iter()
                        .map(|term| match term {
                            Term::Slot(slot) => env[usize::from(*slot)].ok_or(Error::FreeVariable),
                            constant => Ok(*constant),
                        })
                        .collect::<Result<_, _>>()?;
                    Atom {
                        relation: rule.head.relation,
                        terms,
                    }
                }
            };
            trace.push(atom);
        }
        if trace.last() != Some(goal) {
            return Err(Error::WrongGoal);
        }
        // In topological order every non-root must feed a later step.
        if let Some(i) = used[..proof.len() - 1].iter().position(|u| !u) {
            return Err(Error::Unused(i));
        }
        Ok(trace)
    }
}
