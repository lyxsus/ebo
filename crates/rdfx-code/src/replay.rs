//! The ABI is pinned here independently of the producer's embedded modules.
//! Each line derives one ground claim from the preceding checked context.
use crate::{ABI, Line, Result, Row};
use rdfx_kernel::{Atom, Rule, Step, Term, Theory};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Symbols(BTreeMap<String, u32>);

impl Symbols {
    fn constant(&mut self, name: String) -> Term {
        let next = self.0.len() as u32;
        Term::Constant(*self.0.entry(name).or_insert(next))
    }
    fn ground(&mut self, row: Row) -> Atom {
        Atom {
            relation: 0,
            terms: row.into_iter().map(|v| self.constant(v)).collect(),
        }
    }
    fn rule(&mut self, mut clause: Vec<Row>) -> Result<Rule> {
        let head = clause.pop().ok_or("invalid empty ABI clause")?;
        let mut vars = BTreeMap::new();
        let mut pattern = |row: Row| Atom {
            relation: 0,
            terms: row
                .into_iter()
                .map(|v| {
                    if v.starts_with('?') {
                        let next = vars.len() as u16;
                        Term::Slot(*vars.entry(v).or_insert(next))
                    } else {
                        self.constant(v)
                    }
                })
                .collect(),
        };
        Ok(Rule {
            body: clause.into_iter().map(&mut pattern).collect(),
            head: pattern(head),
        })
    }
}

pub(super) fn check(facts: Vec<Row>, goals: Vec<Row>, proof: &[Line]) -> Result<()> {
    if proof.len() != goals.len() {
        return Err("expected exactly one proof per obligation".into());
    }
    let mut names = Symbols::default();
    let policy: Vec<Vec<Row>> = serde_json::from_str(ABI).map_err(|e| e.to_string())?;
    let rules = policy
        .into_iter()
        .map(|r| names.rule(r))
        .collect::<Result<Vec<_>>>()?;
    let kernel = Theory::new(&rules).map_err(|e| e.to_string())?;
    let mut known: Vec<_> = facts.into_iter().map(|f| names.ground(f)).collect();
    let goals: Vec<_> = goals.into_iter().map(|g| names.ground(g)).collect();
    let mut seen = BTreeSet::new();
    for (i, line) in proof.iter().enumerate() {
        let goal = goals.get(line.claim as usize).ok_or("unknown obligation")?;
        if !seen.insert(line.claim) || line.inputs.len() > 32 {
            return Err(format!(
                "duplicate claim or oversized application at line {i}"
            ));
        }
        let mut steps: Vec<_> = line.inputs.iter().copied().map(Step::Assume).collect();
        steps.push(Step::Apply {
            rule: line.rule,
            inputs: (0..steps.len() as u32).collect(),
        });
        kernel
            .check(&known, goal, &steps)
            .map_err(|e| format!("line {i}, obligation {}: {e}", line.claim))?;
        known.push(goal.clone());
    }
    Ok(())
}
