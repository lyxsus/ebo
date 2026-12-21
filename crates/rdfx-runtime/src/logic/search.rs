//! Untrusted finite positive search. A slot in the input is a rigid term,
//! even when its number coincides with a local variable in an applied rule.
use super::Result;
use rdfx_kernel::{Atom, MAX_STEPS, Rule, Step, Term, Theory};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const EXHAUSTED: &str = "rule search budget exhausted; no closure published";
pub const DEFAULT_BUDGET: usize = 1_000_000;
pub const MAX_BUDGET: usize = 10_000_000;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Firing {
    pub rule: usize,
    pub inputs: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Closure {
    pub facts: Vec<Atom>,
    pub ids: BTreeMap<Atom, usize>,
    pub supports: Vec<Vec<Firing>>,
    pub first_round: Vec<Atom>,
    pub rounds: usize,
    pub probes: usize,
    pub given: usize,
}

#[derive(Default)]
struct Index {
    rows: Vec<usize>,
    buckets: BTreeMap<(usize, Term), Vec<usize>>,
}
impl Index {
    fn add(&mut self, id: usize, row: &Atom) {
        self.rows.push(id);
        for (i, t) in row.terms.iter().enumerate() {
            self.buckets.entry((i, *t)).or_default().push(id);
        }
    }

    fn candidates(&self, pattern: &Atom, env: &Bindings) -> &[usize] {
        let mut best = self.rows.as_slice();
        for (i, term) in pattern.terms.iter().enumerate() {
            if let Some(t) = resolve(*term, env) {
                let Some(bucket) = self.buckets.get(&(i, t)) else {
                    return &[];
                };
                if bucket.len() < best.len() {
                    best = bucket;
                }
            }
        }
        best
    }
}

type Bindings = BTreeMap<u16, Term>;

fn resolve(t: Term, env: &Bindings) -> Option<Term> {
    match t {
        Term::Constant(_) => Some(t),
        Term::Slot(i) => env.get(&i).copied(),
    }
}

fn bind(pattern: &Atom, fact: &Atom, env: &mut Bindings) -> bool {
    pattern.relation == fact.relation
        && pattern.terms.len() == fact.terms.len()
        && pattern
            .terms
            .iter()
            .zip(&fact.terms)
            .all(|(p, t)| match *p {
                Term::Constant(_) => p == t,
                Term::Slot(i) => *env.entry(i).or_insert(*t) == *t,
            })
}

struct Round<'a> {
    index: &'a Index,
    current: &'a Closure,
    frontier: usize,
    budget: &'a mut usize,
    pending: BTreeMap<Atom, Vec<Firing>>,
    count: usize,
}

impl Round<'_> {
    fn charge(&mut self) -> Result<()> {
        *self.budget = self.budget.checked_sub(1).ok_or(EXHAUSTED)?;
        Ok(())
    }

    fn visit(
        &mut self,
        rule_id: usize,
        r: &Rule,
        inputs: &mut Vec<usize>,
        env: &Bindings,
    ) -> Result<()> {
        let Some(p) = r.body.get(inputs.len()) else {
            if !inputs.iter().any(|i| *i >= self.frontier) {
                return Ok(());
            }
            let terms = r
                .head
                .terms
                .iter()
                .map(|t| resolve(*t, env).ok_or("unbound rule output"))
                .collect::<std::result::Result<_, _>>()?;
            let head = Atom {
                relation: r.head.relation,
                terms,
            };
            if !self.current.ids.contains_key(&head) {
                self.count += 1;
                if self.count > MAX_STEPS {
                    return Err("rule support limit exceeded".into());
                }
                self.pending.entry(head).or_default().push(Firing {
                    rule: rule_id,
                    inputs: inputs.clone(),
                });
            }
            return Ok(());
        };
        self.charge()?;
        let index = self.index;
        for &id in index.candidates(p, env) {
            self.charge()?;
            let mut next = env.clone();
            if bind(p, &self.current.facts[id], &mut next) {
                inputs.push(id);
                self.visit(rule_id, r, inputs, &next)?;
                inputs.pop();
            }
        }
        Ok(())
    }
}

impl Closure {
    pub fn run(facts: Vec<Atom>, rules: &[Rule], budget: &mut usize) -> Result<Self> {
        if facts.len() > MAX_STEPS || *budget > MAX_BUDGET {
            return Err("rule search input exceeds limits".into());
        }
        Theory::new(rules).map_err(|e| e.to_string())?;
        let start = *budget;
        let mut result = Self {
            given: facts.len(),
            facts,
            ..Self::default()
        };
        let mut index = Index::default();
        for (i, f) in result.facts.iter().enumerate() {
            result.ids.entry(f.clone()).or_insert(i);
            result.supports.push(vec![]);
            index.add(i, f);
        }
        let mut frontier = 0;
        let mut count = 0;
        loop {
            let mut round = Round {
                index: &index,
                current: &result,
                frontier,
                budget,
                pending: BTreeMap::new(),
                count,
            };
            for (id, r) in rules.iter().enumerate() {
                round.visit(id, r, &mut vec![], &Bindings::new())?;
            }
            if round.pending.is_empty() {
                break;
            }
            count = round.count;
            let pending = round.pending;
            if result.facts.len() + pending.len() > MAX_STEPS {
                return Err("rule fact limit exceeded".into());
            }
            frontier = result.facts.len();
            if result.rounds == 0 {
                result.first_round = pending.keys().cloned().collect();
            }
            result.rounds += 1;
            for (fact, supports) in pending {
                let id = result.facts.len();
                index.add(id, &fact);
                result.ids.insert(fact.clone(), id);
                result.facts.push(fact);
                result.supports.push(supports);
            }
        }
        result.probes = start - *budget;
        Ok(result)
    }

    /// Return the dependency slice in topological order. With alternatives
    /// enabled, keep every first-round support and share common subproofs.
    pub fn ancestors(&self, root: usize, alternatives: bool) -> BTreeSet<usize> {
        let mut keep = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            if keep.insert(i) {
                for firing in &self.supports[i] {
                    stack.extend(&firing.inputs);
                    if !alternatives {
                        break;
                    }
                }
            }
        }
        keep
    }

    pub fn program(&self, root: usize) -> Vec<Step> {
        let mut map = BTreeMap::new();
        let mut steps = vec![];
        for i in self.ancestors(root, false) {
            let step = if let Some(f) = self.supports[i].first() {
                Step::Apply {
                    rule: f.rule as u32,
                    inputs: f.inputs.iter().map(|id| map[id]).collect(),
                }
            } else {
                Step::Assume(i as u32)
            };
            map.insert(i, steps.len() as u32);
            steps.push(step);
        }
        steps
    }

    /// Induction over a topological prefix. Each application only gets
    /// already established premises. Recheck alternative firings too.
    pub fn check(&self, rules: &[Rule], original: &[Atom]) -> Result<()> {
        if self.given != original.len()
            || self.facts.get(..self.given) != Some(original)
            || self.supports.len() != self.facts.len()
        {
            return Err("incorrect assertion prefix".into());
        }
        let k = Theory::new(rules).map_err(|e| e.to_string())?;
        for (i, supports) in self.supports.iter().enumerate() {
            if (i < self.given) != supports.is_empty() {
                return Err("missing or misplaced proof".into());
            }
            for firing in supports {
                let mut steps: Vec<_> = firing
                    .inputs
                    .iter()
                    .map(|i| Step::Assume(*i as u32))
                    .collect();
                steps.push(Step::Apply {
                    rule: firing.rule as u32,
                    inputs: (0..steps.len() as u32).collect(),
                });
                k.check(&self.facts[..i], &self.facts[i], &steps)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}
