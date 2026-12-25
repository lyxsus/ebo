//! Untrusted finite positive search. A slot in the input is a rigid term,
//! even when its number coincides with a local variable in an applied rule.
use super::Result;
use ebo_kernel::{Atom, MAX_STEPS, Rule, Step, Term, Theory};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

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
    /// Facts from here on are those that the last round found.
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

    /// Every firing of a rule that uses a new fact, once each: `new` is the
    /// first premise with a new fact. That premise is matched first, so what
    /// earlier rounds joined is not joined again.
    fn fire(&mut self, rule_id: usize, r: &Rule) -> Result<()> {
        for new in 0..r.body.len() {
            // Before the first round no fact is old.
            if new > 0 && self.frontier == 0 {
                break;
            }
            let mut inputs = vec![0; r.body.len()];
            self.visit(rule_id, r, new, 0, &mut inputs, &Bindings::new())?;
        }
        Ok(())
    }

    fn visit(
        &mut self,
        rule_id: usize,
        r: &Rule,
        new: usize,
        matched: usize,
        inputs: &mut [usize],
        env: &Bindings,
    ) -> Result<()> {
        if matched == r.body.len() {
            return self.conclude(rule_id, r, inputs, env);
        }
        // The new premise, then the others from left to right.
        let at = match matched {
            0 => new,
            n if n <= new => n - 1,
            n => n,
        };
        self.charge()?;
        let (index, pattern) = (self.index, &r.body[at]);
        let found = index.candidates(pattern, env);
        // Facts are listed in the order in which they were found.
        let old = found.partition_point(|&id| id < self.frontier);
        let found = match at.cmp(&new) {
            Ordering::Less => &found[..old],
            Ordering::Equal => &found[old..],
            Ordering::Greater => found,
        };
        for &id in found {
            self.charge()?;
            let mut next = env.clone();
            if bind(pattern, &self.current.facts[id], &mut next) {
                inputs[at] = id;
                self.visit(rule_id, r, new, matched + 1, inputs, &next)?;
            }
        }
        Ok(())
    }

    fn conclude(&mut self, rule: usize, r: &Rule, inputs: &[usize], env: &Bindings) -> Result<()> {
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
                rule,
                inputs: inputs.to_vec(),
            });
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
                round.fire(id, r)?;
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
            for (fact, mut supports) in pending {
                // The first support is the one that a proof shows.
                supports.sort_unstable();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// All firings of a rule in body order, those of old facts too.
    fn join(
        rule: &Rule,
        facts: &[Atom],
        inputs: &mut Vec<usize>,
        env: &Bindings,
    ) -> Vec<Vec<usize>> {
        let Some(pattern) = rule.body.get(inputs.len()) else {
            return vec![inputs.clone()];
        };
        let mut found = vec![];
        for (id, fact) in facts.iter().enumerate() {
            let mut next = env.clone();
            if bind(pattern, fact, &mut next) {
                inputs.push(id);
                found.extend(join(rule, facts, inputs, &next));
                inputs.pop();
            }
        }
        found
    }

    /// Facts with their supports, found by joining everything every round.
    fn naive(mut facts: Vec<Atom>, rules: &[Rule]) -> (Vec<Atom>, Vec<Vec<Firing>>, usize) {
        let mut supports = vec![vec![]; facts.len()];
        for rounds in 0.. {
            let mut pending = BTreeMap::<Atom, Vec<Firing>>::new();
            for (id, r) in rules.iter().enumerate() {
                for inputs in join(r, &facts, &mut vec![], &Bindings::new()) {
                    let mut env = Bindings::new();
                    for (pattern, &i) in r.body.iter().zip(&inputs) {
                        assert!(bind(pattern, &facts[i], &mut env));
                    }
                    let terms = r.head.terms.iter().map(|t| resolve(*t, &env).unwrap());
                    let head = Atom {
                        relation: r.head.relation,
                        terms: terms.collect(),
                    };
                    if !facts.contains(&head) {
                        let firing = Firing { rule: id, inputs };
                        pending.entry(head).or_default().push(firing);
                    }
                }
            }
            if pending.is_empty() {
                return (facts, supports, rounds);
            }
            for (fact, firings) in pending {
                facts.push(fact);
                supports.push(firings);
            }
        }
        unreachable!()
    }

    #[test]
    fn finds_the_facts_and_supports_of_joining_everything() {
        let mut seed = 7u64;
        let mut pick = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut deepest = 0;
        let mut widest = 0;
        for _ in 0..400 {
            let facts: BTreeSet<_> = (0..1 + pick(9))
                .map(|_| Atom {
                    relation: 0,
                    terms: (0..3)
                        .map(|i| Term::Constant(pick(if i == 1 { 3 } else { 6 }) as _))
                        .collect(),
                })
                .collect();
            let mut rules = vec![];
            for _ in 0..1 + pick(3) {
                let body: Vec<_> = (0..1 + pick(3))
                    .map(|_| Atom {
                        relation: 0,
                        terms: (0..3)
                            .map(|i| match pick(5) {
                                0 => Term::Constant(pick(3) as _),
                                _ if i == 1 && pick(3) > 0 => Term::Constant(pick(3) as _),
                                _ => Term::Slot(pick(4) as _),
                            })
                            .collect(),
                    })
                    .collect();
                let slots: Vec<_> = body.iter().flat_map(|a| a.terms.iter().copied()).collect();
                let head = Atom {
                    relation: 0,
                    terms: (0..3)
                        .map(|_| slots[pick(slots.len() as u64) as usize])
                        .collect(),
                };
                rules.push(Rule { body, head });
            }
            let facts: Vec<_> = facts.into_iter().collect();
            if Theory::new(&rules).is_err() {
                continue;
            }
            let mut budget = MAX_BUDGET;
            let found = Closure::run(facts.clone(), &rules, &mut budget).unwrap();
            let (all, supports, rounds) = naive(facts, &rules);
            assert_eq!(found.facts, all, "{rules:?}");
            assert_eq!(found.supports, supports, "{rules:?}");
            assert_eq!(found.rounds, rounds);
            deepest = deepest.max(rounds);
            widest = widest.max(supports.iter().map(Vec::len).max().unwrap_or(0));
        }
        assert!(
            deepest > 3 && widest > 3,
            "{deepest} rounds, {widest} supports"
        );
    }
}
