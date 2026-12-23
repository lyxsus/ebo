//! Specialize variable predicates against examples. A positive match only
//! proposes a clause. Acceptance requires a derivation on rigid parameters.
use super::{
    Clause, Part, Policy, Result, Symbols, assertions,
    search::{Closure, EXHAUSTED},
};
use crate::{proof::Instruction, view::View};
use ebo_core::Iri;
use ebo_kernel::{Atom, Step, Term, Theory};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

const MAX_PROPOSALS: usize = 256;
const MODEL_ROWS: usize = 64;

enum Verdict {
    Proved(Vec<Step>),
    Counterexample(Json),
    Exhausted,
}

pub struct RuleProof {
    policy: Rc<Policy>,
    claim: Clause,
    outcome: Verdict,
    probes: usize,
}

impl RuleProof {
    pub fn prove(policy: Rc<Policy>, claim: Clause, mut budget: usize) -> Result<Self> {
        Self::search(policy, claim, &mut budget)
    }
    fn search(policy: Rc<Policy>, claim: Clause, budget: &mut usize) -> Result<Self> {
        let before = *budget;
        let mut symbols = Symbols::default();
        let base = symbols.rules(&policy);
        let query = symbols.clause(&claim);
        let outcome = match Closure::run(query.body.clone(), &base, budget) {
            Err(e) if e == EXHAUSTED => Verdict::Exhausted,
            Err(e) => return Err(e),
            Ok(result) => {
                if let Some(&i) = result.ids.get(&query.head) {
                    let steps = result.program(i);
                    Theory::new(&base)
                        .and_then(|k| k.check_rule(&query, &steps))
                        .map_err(|e| e.to_string())?;
                    Verdict::Proved(steps)
                } else {
                    // The variables name distinct fresh elements of the finite
                    // least model. No identification with a policy IRI is legal.
                    let show = |a: &Atom| {
                        a.terms
                            .iter()
                            .map(|t| match *t {
                                Term::Constant(i) => json!(symbols.names[i as usize].as_str()),
                                Term::Slot(i) => json!({"fresh":i}),
                            })
                            .collect::<Vec<_>>()
                    };
                    Verdict::Counterexample(
                        json!({"premises":query.body.iter().map(show).collect::<Vec<_>>(),
                        "missing":show(&query.head),"size":result.facts.len(),
                        "model":result.facts.iter().take(MODEL_ROWS).map(show).collect::<Vec<_>>(),
                        "truncated":result.facts.len()>MODEL_ROWS}),
                    )
                }
            }
        };
        Ok(Self {
            policy,
            claim,
            outcome,
            probes: before - *budget,
        })
    }
    pub fn claim(&self) -> &Clause {
        &self.claim
    }
    pub fn status(&self) -> &'static str {
        match self.outcome {
            Verdict::Proved(_) => "proved",
            Verdict::Counterexample(_) => "counterexample",
            Verdict::Exhausted => "exhausted",
        }
    }
    pub fn verify(&self, policy: &Policy, expected: &Clause) -> bool {
        if policy != &*self.policy || expected != &self.claim {
            return false;
        }
        let Verdict::Proved(steps) = &self.outcome else {
            return false;
        };
        let mut symbols = Symbols::default();
        let base = symbols.rules(policy);
        let claim = symbols.clause(expected);
        Theory::new(&base)
            .and_then(|k| k.check_rule(&claim, steps))
            .is_ok()
    }
    pub fn report(&self) -> Json {
        let mut out = json!({"kind":"ruleProof","status":self.status(),"claim":self.claim.report(),"probes":self.probes});
        match &self.outcome {
            Verdict::Proved(steps) => {
                out["proof"] = json!(steps.iter().map(Instruction::from).collect::<Vec<_>>())
            }
            Verdict::Counterexample(model) => out["counterexample"] = model.clone(),
            Verdict::Exhausted => (),
        }
        out
    }
    pub(super) fn steps(&self) -> Result<&[Step]> {
        if let Verdict::Proved(steps) = &self.outcome {
            Ok(steps)
        } else {
            Err("a shortcut requires a proved rule".into())
        }
    }
}

/// A template's predicate variables are the unknowns. Non-predicate slots
/// stay universally quantified, including intermediates shared by two edges.
/// The label relation is held out from the candidate body.
fn specialize(
    symbols: &mut Symbols,
    facts: &[Atom],
    shape: &Clause,
    budget: &mut usize,
    candidates: &mut BTreeSet<Clause>,
) -> Result<()> {
    if !matches!(shape.head[1], Part::Name(_)) {
        return Err("learning requires a fixed head predicate".into());
    }
    let mut matcher = symbols.clause(shape);
    let mut holes = BTreeMap::new();
    for (pattern, atom) in shape.body.iter().zip(&matcher.body) {
        if let Part::Var(name) = &pattern[1] {
            holes.insert(name.clone(), atom.terms[1]);
        }
    }
    if holes.is_empty() {
        return Err("template has no predicate variables".into());
    }
    // A separate internal relation carries the positive label pair.
    matcher.body.insert(
        0,
        Atom {
            relation: 1,
            terms: vec![matcher.head.terms[0], matcher.head.terms[2]],
        },
    );
    matcher.head = Atom {
        relation: 2,
        terms: holes.values().copied().collect(),
    };
    let result = Closure::run(facts.to_vec(), &[matcher], budget)?;
    for row in &result.facts[result.given..] {
        let values = holes
            .keys()
            .zip(row.terms.iter())
            .map(|(name, t)| {
                let Term::Constant(i) = t else {
                    unreachable!("ground training data")
                };
                (name, Part::Name(symbols.names[*i as usize].clone()))
            })
            .collect::<BTreeMap<_, _>>();
        let bind = |part: &Part| match part {
            Part::Var(name) => values.get(name).cloned().unwrap_or_else(|| part.clone()),
            _ => part.clone(),
        };
        let body = shape
            .body
            .iter()
            .map(|row| row.each_ref().map(bind))
            .collect();
        candidates.insert(Clause::new(body, shape.head.each_ref().map(bind))?);
        if candidates.len() > MAX_PROPOSALS {
            return Err("rule discovery exceeded 256 proposals".into());
        }
    }
    Ok(())
}

pub struct RuleDiscovery {
    policy: Rc<Policy>,
    results: Vec<Rc<RuleProof>>,
    proposed: usize,
    probes: usize,
    exhausted: bool,
}

impl RuleDiscovery {
    pub fn discover(
        policy: Rc<Policy>,
        view: &View,
        label: &Iri,
        templates: &[Clause],
        mut budget: usize,
    ) -> Result<Self> {
        if templates.is_empty() || templates.len() > 32 {
            return Err("expected 1..=32 rule templates".into());
        }
        let before = budget;
        let mut symbols = Symbols::default();
        let facts = assertions(view)?
            .iter()
            .map(|row| {
                let mut atom = symbols.row(row);
                if &row[1] == label {
                    atom.relation = 1;
                    atom.terms.remove(1);
                }
                atom
            })
            .collect::<Vec<_>>();
        if !facts.iter().any(|a| a.relation == 1) {
            return Err("training snapshot has no positive labels".into());
        }
        let mut candidates = BTreeSet::new();
        let mut exhausted = false;
        for template in templates {
            if let Err(e) = specialize(&mut symbols, &facts, template, &mut budget, &mut candidates)
            {
                if e == EXHAUSTED {
                    exhausted = true;
                    break;
                }
                return Err(e);
            }
        }
        let proposed = candidates.len();
        let mut results = Vec::new();
        for c in candidates {
            if exhausted {
                break;
            }
            let result = RuleProof::search(policy.clone(), c, &mut budget)?;
            exhausted = matches!(result.outcome, Verdict::Exhausted);
            results.push(Rc::new(result));
        }
        Ok(Self {
            policy,
            results,
            proposed,
            probes: before - budget,
            exhausted,
        })
    }
    pub fn results(&self) -> &[Rc<RuleProof>] {
        &self.results
    }
    pub fn report(&self) -> Json {
        json!({"kind":"ruleDiscovery","status":if self.exhausted{"exhausted"}else{"complete"},
          "probes":self.probes,"proposed":self.proposed,"checked":self.results.len(),
          "proved":self.results.iter().filter(|p|matches!(p.outcome,Verdict::Proved(_))).count(),
          "results":self.results.iter().map(|p|p.report()).collect::<Vec<_>>()})
    }
}

/// A reusable plan keeps the entire original theory for fallback. Shortcuts
/// are templates for proofs. They never enter the verifier's axiom table.
pub struct RulePlan {
    pub(super) base: Rc<Policy>,
    pub(super) shortcuts: Vec<Rc<RuleProof>>,
}

impl RulePlan {
    pub(crate) fn base(&self) -> &Rc<Policy> {
        &self.base
    }
    fn admit(base: Rc<Policy>, proofs: impl IntoIterator<Item = Rc<RuleProof>>) -> Result<Self> {
        let mut symbols = Symbols::default();
        let mut known = symbols.rules(&base).into_iter().collect::<BTreeSet<_>>();
        let mut shortcuts = vec![];
        for p in proofs {
            if !p.verify(&base, p.claim()) {
                return Err("shortcut is unproved or belongs to a different theory".into());
            }
            if known.insert(symbols.clause(p.claim())) {
                shortcuts.push(p);
            }
        }
        Ok(Self { base, shortcuts })
    }
    pub fn one(policy: Rc<Policy>, proof: Rc<RuleProof>) -> Result<Self> {
        Self::admit(policy, [proof])
    }
    pub fn from_search(policy: Rc<Policy>, search: &RuleDiscovery) -> Result<Self> {
        if policy != search.policy {
            return Err("discovery belongs to a different theory".into());
        }
        Self::admit(
            policy,
            search
                .results
                .iter()
                .filter(|p| matches!(p.outcome, Verdict::Proved(_)))
                .cloned(),
        )
    }
    pub fn shortcuts(&self) -> &[Rc<RuleProof>] {
        &self.shortcuts
    }
    pub fn report(&self) -> Json {
        json!({"kind":"rulePlan","observation":"membership","base":self.base.0.len(),
            "shortcuts":self.shortcuts.iter().map(|p|p.report()).collect::<Vec<_>>(),"fallback":"baseTheory"})
    }
}
