//! Certificates for comparing the proof kernel with its Lean model, valid and
//! broken ones, with the kernel's answer. The output is always the same.
//!
//! ```sh
//! cargo run -p ebo-runtime --example kernel_cases > target/kernel.cases
//! ```
use ebo_kernel::{
    Atom, Error, MAX_STEPS, MAX_WIDTH, Rule, Step,
    Term::{Constant as C, Slot as V},
    Theory,
};
use ebo_runtime::obligation::{Case, Kind};
use std::collections::BTreeMap;

/// SplitMix64, so that the cases do not depend on a library version.
struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
    fn once_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

#[derive(Default)]
struct Cases {
    text: String,
    answers: BTreeMap<String, usize>,
}
impl Cases {
    fn add(&mut self, kind: Kind, name: &str, rules: &[Rule], claim: &Rule, steps: &[Step]) {
        let answer = Theory::new(rules).and_then(|theory| match kind {
            Kind::Check => theory.check(&claim.body, &claim.head, steps),
            Kind::Rule => theory.check_rule(claim, steps),
        });
        let label = match &answer {
            Ok(_) => "accepted".into(),
            Err(e) => format!("{e:?}").split('(').next().unwrap().to_string(),
        };
        *self.answers.entry(label).or_default() += 1;
        Case {
            kind,
            name,
            rules,
            facts: &claim.body,
            goal: &claim.head,
            steps,
        }
        .write(&mut self.text, &answer);
    }
}

fn atom(relation: u32, terms: Vec<ebo_kernel::Term>) -> Atom {
    Atom { relation, terms }
}

/// Relation `r` has `r + 1` terms. Few symbols make accidental matches common.
fn pattern(random: &mut Random, slots: usize) -> Atom {
    let relation = random.below(3) as u32;
    let terms = (0..=relation)
        .map(|_| {
            if slots == 0 || random.once_in(5) {
                C(random.below(3) as u32)
            } else {
                V(random.below(slots) as u16)
            }
        })
        .collect();
    atom(relation, terms)
}

/// Apply rules forward to whatever was derived so far.
fn problem(random: &mut Random, kind: Kind) -> (Vec<Rule>, Rule, Vec<Step>) {
    let rules: Vec<_> = (0..1 + random.below(4))
        .map(|_| Rule {
            body: (0..random.below(4)).map(|_| pattern(random, 3)).collect(),
            head: pattern(random, 3),
        })
        .filter(|r| Theory::new(std::slice::from_ref(r)).is_ok())
        .collect();
    let slots = if matches!(kind, Kind::Rule) { 4 } else { 0 };
    let facts: Vec<_> = (0..1 + random.below(5))
        .map(|_| pattern(random, slots))
        .collect();
    let mut steps: Vec<_> = (0..facts.len() as u32).map(Step::Assume).collect();
    let mut trace = facts.clone();
    for _ in 0..random.below(30) {
        if rules.is_empty() {
            break;
        }
        let rule = random.below(rules.len());
        let inputs: Vec<_> = rules[rule]
            .body
            .iter()
            .map(|p| {
                let rows: Vec<_> = (0..trace.len())
                    .filter(|&i| trace[i].relation == p.relation)
                    .collect();
                if rows.is_empty() {
                    0
                } else {
                    rows[random.below(rows.len())] as u32
                }
            })
            .collect();
        if let Some(head) = conclude(&rules[rule], &inputs, &trace) {
            trace.push(head);
            steps.push(Step::Apply {
                rule: rule as u32,
                inputs,
            });
        }
    }
    let goal = trace.last().unwrap().clone();
    let steps = prune(&steps);
    (
        rules,
        Rule {
            body: facts,
            head: goal,
        },
        steps,
    )
}

fn conclude(rule: &Rule, inputs: &[u32], trace: &[Atom]) -> Option<Atom> {
    let mut env = BTreeMap::new();
    for (p, &i) in rule.body.iter().zip(inputs) {
        let row = &trace[i as usize];
        if p.relation != row.relation {
            return None;
        }
        for (p, a) in p.terms.iter().zip(&row.terms) {
            let expected = match p {
                V(s) => *env.entry(*s).or_insert(*a),
                c => *c,
            };
            if expected != *a {
                return None;
            }
        }
    }
    let terms = rule.head.terms.iter().map(|t| match t {
        V(s) => env[s],
        c => *c,
    });
    Some(atom(rule.head.relation, terms.collect()))
}

/// Keep the steps that the last one needs, and renumber them.
fn prune(steps: &[Step]) -> Vec<Step> {
    let mut needed = vec![false; steps.len()];
    *needed.last_mut().unwrap() = true;
    for (i, step) in steps.iter().enumerate().rev() {
        if let (true, Step::Apply { inputs, .. }) = (needed[i], step) {
            for &n in inputs {
                needed[n as usize] = true;
            }
        }
    }
    let mut number = vec![0; steps.len()];
    let mut kept = Vec::new();
    for (i, step) in steps.iter().enumerate().filter(|(i, _)| needed[*i]) {
        number[i] = kept.len() as u32;
        kept.push(match step {
            Step::Apply { rule, inputs } => Step::Apply {
                rule: *rule,
                inputs: inputs.iter().map(|&n| number[n as usize]).collect(),
            },
            step => step.clone(),
        });
    }
    kept
}

/// One change that a wrong or hostile certificate could contain.
fn damage(random: &mut Random, rules: &mut [Rule], claim: &mut Rule, steps: &mut Vec<Step>) {
    let at = random.below(steps.len());
    match random.below(9) {
        0 => {
            let i = random.below(claim.head.terms.len());
            claim.head.terms[i] = if random.once_in(2) { V(9) } else { C(9) };
        }
        1 => claim.head.relation += 1,
        2 => {
            steps.remove(at);
        }
        3 => steps.insert(at, Step::Assume(random.below(6) as u32)),
        4 => {
            let other = random.below(steps.len());
            steps.swap(at, other);
        }
        5 => {
            let i = random.below(claim.body.len());
            let terms = &mut claim.body[i].terms;
            let j = random.below(terms.len());
            terms[j] = if random.once_in(2) { V(1) } else { C(2) };
        }
        6 if !rules.is_empty() => {
            let i = random.below(rules.len());
            let terms = &mut rules[i].head.terms;
            let j = random.below(terms.len());
            terms[j] = V(random.below(4) as u16);
        }
        _ => {
            let bound = steps.len() + 2;
            match &mut steps[at] {
                Step::Assume(n) => *n = random.below(7) as u32,
                Step::Apply { rule, inputs } => match random.below(4) {
                    0 => *rule = random.below(5) as u32,
                    1 => inputs.push(0),
                    _ if inputs.is_empty() => *rule += 1,
                    _ => {
                        let i = random.below(inputs.len());
                        inputs[i] = random.below(bound) as u32;
                    }
                },
            }
        }
    }
}

/// Both sides of every limit.
fn limits(cases: &mut Cases) {
    let claim = |body, head| Rule { body, head };
    let wide = |n| atom(0, vec![C(1); n]);
    let assume = [Step::Assume(0)];
    for n in [MAX_WIDTH, MAX_WIDTH + 1] {
        let c = claim(vec![wide(n)], wide(n));
        cases.add(Kind::Check, "atom-width", &[], &c, &assume);
        let fact = claim(vec![wide(1)], wide(1));
        let body = claim(vec![wide(1); n], wide(1));
        cases.add(Kind::Check, "rule-width", &[body], &fact, &assume);
        let slot = |i| atom(0, vec![V(i as u16)]);
        let c = claim(vec![slot(n - 1)], slot(n - 1));
        cases.add(Kind::Rule, "slot-number", &[], &c, &assume);
        cases.add(Kind::Check, "ground", &[], &c, &assume);
    }
    let unit = atom(0, vec![]);
    let step = claim(vec![unit.clone()], unit.clone());
    let c = claim(vec![unit.clone()], unit.clone());
    for n in [0, 1, MAX_STEPS, MAX_STEPS + 1] {
        let steps: Vec<_> = (0..n as u32)
            .map(|i| match i.checked_sub(1) {
                None => Step::Assume(0),
                Some(i) => Step::Apply {
                    rule: 0,
                    inputs: vec![i],
                },
            })
            .collect();
        cases.add(
            Kind::Check,
            "steps",
            std::slice::from_ref(&step),
            &c,
            &steps,
        );
    }
    for n in [MAX_STEPS, MAX_STEPS + 1] {
        cases.add(Kind::Check, "rules", &vec![step.clone(); n], &c, &assume);
    }
    // One application costs 1 + 255 for the premise and as much for the head,
    // so 2,047 of them and the two checks before use the whole work budget.
    let row = wide(255);
    let copy = claim(vec![row.clone()], row.clone());
    let c = claim(vec![row.clone()], row);
    for n in [2047, 2048] {
        let steps: Vec<_> = std::iter::once(Step::Assume(0))
            .chain((0..n).map(|i| Step::Apply {
                rule: 0,
                inputs: vec![i],
            }))
            .collect();
        cases.add(Kind::Check, "work", std::slice::from_ref(&copy), &c, &steps);
    }
}

fn main() {
    let mut cases = Cases::default();
    limits(&mut cases);
    let mut random = Random(1);
    for i in 0..4000 {
        for (kind, name) in [(Kind::Check, "facts"), (Kind::Rule, "slots")] {
            let (mut rules, mut claim, mut steps) = problem(&mut random, kind);
            cases.add(kind, &format!("{name}-{i}"), &rules, &claim, &steps);
            damage(&mut random, &mut rules, &mut claim, &mut steps);
            cases.add(kind, &format!("{name}-{i}-damaged"), &rules, &claim, &steps);
        }
    }
    print!("{}", cases.text);
    eprintln!("{:?}", cases.answers);
    // Every error has to occur, or the comparison says nothing about it.
    for error in [
        Error::Limit,
        Error::Empty,
        Error::FreeVariable,
        Error::NonGround,
        Error::Assumption(0),
        Error::Reference(0),
        Error::UnknownRule(0),
        Error::Mismatch(0),
        Error::Unused(0),
        Error::WrongGoal,
    ] {
        let name = format!("{error:?}");
        let name = name.split('(').next().unwrap();
        assert!(cases.answers.contains_key(name), "no case gives {name}");
    }
}
