//! Eliminate learned rules before any fact or explanation is returned.
//! The final DAG contains only input assertions and original rule firings.
use super::{
    Derivation, Result, RulePlan, Symbols, assertions,
    search::{Closure, Firing},
};
use crate::view::View;
use rdfx_kernel::{Atom, MAX_STEPS, Rule, Step, Theory};
use std::rc::Rc;

struct Expansion {
    output: Closure,
    work: usize,
    supports: usize,
}
impl Expansion {
    fn insert(&mut self, fact: &Atom, firing: Firing) -> Result<usize> {
        self.work = self
            .work
            .checked_sub(1)
            .ok_or("proof expansion limit exceeded")?;
        let id = if let Some(id) = self.output.ids.get(fact) {
            *id
        } else {
            let n = self.output.facts.len();
            if n >= MAX_STEPS {
                return Err("expanded fact limit exceeded".into());
            }
            self.output.facts.push(fact.clone());
            self.output.ids.insert(fact.clone(), n);
            self.output.supports.push(vec![]);
            n
        };
        // Different shortcuts can recover one intermediate. Share that node
        // and never introduce back edges or replace an original assertion.
        if id >= self.output.given
            && firing.inputs.iter().all(|n| *n < id)
            && !self.output.supports[id].contains(&firing)
        {
            self.supports += 1;
            if self.supports > MAX_STEPS {
                return Err("expanded support limit exceeded".into());
            }
            self.output.supports[id].push(firing);
        }
        Ok(id)
    }

    fn expand(plan: &RulePlan, base: &[Rule], source: &Closure) -> Result<Closure> {
        let given = source.given;
        let mut builder = Self {
            output: Closure {
                given,
                first_round: source.first_round.clone(),
                rounds: source.rounds,
                probes: source.probes,
                facts: source.facts[..given].to_vec(),
                supports: vec![vec![]; given],
                ids: source.facts[..given]
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(i, f)| (f, i))
                    .collect(),
            },
            work: MAX_STEPS * 8,
            supports: 0,
        };
        let k = Theory::new(base).map_err(|e| e.to_string())?;
        let mut mapped: Vec<usize> = (0..given).collect();
        for (i, alternatives) in source.supports.iter().enumerate().skip(given) {
            let goal = &source.facts[i];
            for firing in alternatives {
                let inputs = firing.inputs.iter().map(|&n| mapped[n]).collect::<Vec<_>>();
                if firing.rule < base.len() {
                    builder.insert(
                        goal,
                        Firing {
                            rule: firing.rule,
                            inputs,
                        },
                    )?;
                    continue;
                }
                let shortcut = plan
                    .shortcuts
                    .get(firing.rule - base.len())
                    .ok_or("unknown shortcut")?;
                let proof = shortcut.steps()?;
                if proof.len() > builder.work {
                    return Err("proof expansion limit exceeded".into());
                }
                let premises = inputs
                    .iter()
                    .map(|n| builder.output.facts[*n].clone())
                    .collect::<Vec<_>>();
                // A malicious proposal or an incorrect match fails here, even
                // if the corresponding rule-schema check were to be skipped.
                let trace = k.check(&premises, goal, proof).map_err(|e| e.to_string())?;
                let mut local = Vec::new();
                for (step, atom) in proof.iter().zip(trace) {
                    let row = match step {
                        Step::Assume(n) => inputs[*n as usize],
                        Step::Apply { rule, inputs: refs } => builder.insert(
                            &atom,
                            Firing {
                                rule: *rule as usize,
                                inputs: refs.iter().map(|r| local[*r as usize]).collect(),
                            },
                        )?,
                    };
                    local.push(row);
                }
            }
            mapped.push(
                *builder
                    .output
                    .ids
                    .get(goal)
                    .ok_or("unexplained optimized fact")?,
            );
        }
        if builder.output.ids.keys().ne(source.ids.keys()) {
            return Err("shortcut changed the closure".into());
        }
        Ok(builder.output)
    }
}

impl Derivation {
    pub fn optimized(view: Rc<View>, plan: &RulePlan, mut budget: usize) -> Result<Self> {
        let mut symbols = Symbols::default();
        let given: Vec<_> = assertions(&view)?.iter().map(|r| symbols.row(r)).collect();
        let mut rules = symbols.rules(&plan.base);
        let base = rules.len();
        for p in &plan.shortcuts {
            rules.push(symbols.clause(p.claim()));
        }
        let found = Closure::run(given.clone(), &rules, &mut budget)?;
        let hits = found
            .supports
            .iter()
            .flatten()
            .filter(|f| f.rule >= base)
            .count();
        let result = Expansion::expand(plan, &rules[..base], &found)?;
        result.check(&rules[..base], &given)?;
        Ok(Self {
            view,
            policy: plan.base.clone(),
            symbols,
            result,
            shortcuts: hits,
        })
    }
}
