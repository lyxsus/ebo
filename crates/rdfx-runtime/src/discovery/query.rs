//! Finite membership oracle for a selected positive key. The domain is a
//! subset lattice of assertions, never a set of inferred conclusions.
use super::{Result, protocol::batches};
use crate::{
    algebra::{Key, Operation, Operator, Plan, Step},
    exact::integer,
    reason::{Basis, Regime},
    view::{Data, View},
};
use oxrdf::vocab::{rdf, rdfs};
use rdfx_data::Dataset;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

fn positive(plan: &Plan) -> bool {
    let mut todo = vec![plan];
    let mut visited = BTreeSet::new();
    while let Some(p) = todo.pop() {
        if !visited.insert(std::rc::Rc::as_ptr(&p.op)) {
            continue;
        }
        match p.op.as_ref() {
            Operation::Leaf { contracts, .. } if contracts.is_empty() => {}
            Operation::Project(inner, _) => todo.push(inner),
            Operation::Combine(Operator::Join | Operator::Union, l, r) => todo.extend([l, r]),
            _ => return false,
        }
    }
    true
}

struct Reference {
    witnesses: Vec<usize>,
    answers: Vec<bool>,
    bits: Vec<Json>,
}

fn explain(e: impl ToString) -> String {
    e.to_string()
}

pub(crate) fn dependencies(
    view: &View,
    plan: &Plan,
    key: &Key,
) -> Result<(Vec<oxrdf::Triple>, Vec<Json>, usize)> {
    if !positive(plan)
        || view.is_canonical()
        || !matches!(view.profile, Regime::None | Regime::Subclass)
    {
        return Err(
            "need a positive, unannotated join/union/projection under none or subclass".into(),
        );
    }
    if key.len() != plan.columns.len() {
        return Err("selected key arity does not match pattern".into());
    }
    let data = view.asserted();
    let name = oxrdf::GraphName::DefaultGraph;
    let graph = data.dataset.graph(&name).ok_or("missing assertions")?;
    if graph.triples().len() > 128 {
        return Err("finite query audit supports at most 128 assertion triples".into());
    }
    let tracked = View::tracked(
        data.clone().into(),
        view.profile,
        name.clone(),
        view.complete.clone(),
    )
    .map_err(explain)?;
    let rows = tracked.evaluate(plan).map_err(explain)?;
    let proofs = rows
        .keys
        .get(key)
        .ok_or("select a present key on the maximal graph")?;
    let mut pending = vec![];
    for step in proofs.iter().flatten() {
        let Step::Body { derivations, .. } = step.as_ref() else {
            return Err("unsupported proof observation".into());
        };
        pending.extend(derivations.iter().flat_map(|p| p.roots().iter().copied()));
    }
    // Follow *all* direct firings, including alternative subclass
    // paths and cycles. A single display proof would miss alternatives.
    let mut parents = BTreeMap::<usize, Vec<usize>>::new();
    for d in tracked.supports().ok_or("missing derivations")? {
        parents.entry(d.conclusion).or_default().extend(&d.premises);
    }
    let mut seen = BTreeSet::new();
    let mut positions = vec![];
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(edges) = parents.get(&id) {
            pending.extend_from_slice(edges);
        }
        if let Basis::Asserted(a) = &tracked.fact(id).basis {
            let p = a.triple[1].text();
            let layer = if p == rdf::TYPE.as_str() {
                1
            } else if p == rdfs::SUB_CLASS_OF.as_str() {
                2
            } else {
                0
            };
            positions.push((layer, a.events.first().copied().unwrap_or(id), id));
        }
    }
    positions.sort();
    let n = positions.len();
    if !(1..=8).contains(&n) {
        return Err(format!(
            "audit requires 1..8 relevant assertions, found {n}"
        ));
    }
    let mut triples = vec![];
    let mut bits = vec![];
    for (i, (_, _, id)) in positions.into_iter().enumerate() {
        let Basis::Asserted(a) = &tracked.fact(id).basis else {
            return Err("expected assertion".into());
        };
        triples.push(
            graph
                .triples()
                .nth(id)
                .ok_or("missing asserted triple")?
                .clone(),
        );
        let origins:Vec<_>=a.origins.iter().map(|o|json!({"source":o.source.as_ref(),"events":o.events,
                "ranges":o.ranges.iter().map(|r|[u32::from(r.start()),u32::from(r.end())]).collect::<Vec<_>>()})).collect();
        bits.push(json!({"bit":i,"triple":a.triple.each_ref().map(|x|x.text()),"origins":origins}));
    }
    Ok((triples, bits, proofs.len()))
}

impl Reference {
    fn new(view: &View, plan: &Plan, key: &Key) -> Result<Self> {
        let (triples, bits, proof_count) = dependencies(view, plan, key)?;
        let n = triples.len();
        let axes: std::collections::HashMap<_, _> = triples
            .iter()
            .enumerate()
            .map(|(i, t)| (t, 1usize << i))
            .collect();
        let data = view.asserted();
        let name = oxrdf::GraphName::DefaultGraph;
        let graph = data.dataset.graph(&name).ok_or("missing assertions")?;
        // Only the finite reference oracle enumerates assertion subsets.
        // Rebuild from the original triples, never filter an inferred view.
        let mut witnesses = vec![];
        for mask in 0..1usize << n {
            let triples = graph
                .triples()
                .filter(|t| axes.get(*t).is_none_or(|bit| mask & bit != 0))
                .cloned();
            let source = Data::new(format!("audit/{mask}"), Dataset::from_triples(triples));
            let trial = View::new(
                source.into(),
                view.profile,
                name.clone(),
                view.complete.clone(),
            )
            .map_err(explain)?;
            let result = trial.evaluate(plan).map_err(explain)?;
            witnesses.push(result.keys.get(key).map_or(0, Vec::len));
        }
        if witnesses.last() != Some(&proof_count) {
            return Err("maximal view changed during audit".into());
        }
        let answers: Vec<_> = witnesses.iter().map(|&k| k != 0).collect();
        // Every cover relation must be monotone before generalizing labels.
        for (m, &yes) in answers.iter().enumerate() {
            if yes && (0..n).any(|i| !answers[m | 1 << i]) {
                return Err("monotonicity check failed".into());
            }
        }
        Ok(Self {
            witnesses,
            answers,
            bits,
        })
    }
}

#[derive(Default)]
struct Bounds {
    yes: BTreeSet<usize>,
    no: BTreeSet<usize>,
    log: Vec<(usize, bool)>,
}

fn subset(a: usize, b: usize) -> bool {
    a & b == a
}

impl Bounds {
    fn decide(&self, x: usize) -> Option<bool> {
        if self.yes.iter().any(|&a| subset(a, x)) {
            Some(true)
        } else if self.no.iter().any(|&a| subset(x, a)) {
            Some(false)
        } else {
            None
        }
    }
    fn ask(&mut self, x: usize, budget: usize, oracle: &impl Fn(usize) -> bool) -> Option<bool> {
        if let Some(v) = self.decide(x) {
            return Some(v);
        }
        if self.log.len() >= budget {
            return None;
        }
        let v = oracle(x);
        self.log.push((x, v));
        if v {
            self.yes.retain(|&m| !subset(x, m));
            self.yes.insert(x);
        } else {
            self.no.retain(|&m| !subset(m, x));
            self.no.insert(x);
        }
        Some(v)
    }
    fn learn(n: usize, budget: usize, oracle: impl Fn(usize) -> bool) -> Self {
        let mut b = Self::default();
        'outer: while let Some(mut x) = (0..1 << n).rev().find(|&x| b.decide(x).is_none()) {
            match b.ask(x, budget, &oracle) {
                None => break,
                Some(false) => continue,
                Some(true) => {
                    for i in 0..n {
                        let smaller = x & !(1 << i);
                        if smaller == x {
                            continue;
                        }
                        match b.ask(smaller, budget, &oracle) {
                            Some(true) => x = smaller,
                            Some(false) => {}
                            None => break 'outer,
                        }
                    }
                }
            }
        }
        b
    }
    fn audit(&self, reference: &[bool], budget: usize) -> Result<Json> {
        if self
            .yes
            .iter()
            .any(|&p| self.no.iter().any(|&n| subset(p, n)))
        {
            return Err("overlapping boundary certificates".into());
        }
        let mut unknown = vec![];
        let mut correct = 0;
        for (mask, &answer) in reference.iter().enumerate() {
            let v = self.decide(mask);
            if v.is_some_and(|p| p != answer) {
                return Err("inconsistent boundary certificate".into());
            }
            if v.is_none() {
                unknown.push(mask);
            }
            if v.unwrap_or(false) == answer {
                correct += 1;
            }
        }
        Ok(
            json!({"status":if unknown.is_empty(){"verified"}else{"residual"},"budget":budget,
            "strategy":"greatest undecided mask, then try deleting one bit at a time in ascending order, predict false when unresolved",
            "questions":self.log,"positive":self.yes,"negative":self.no,"candidateCorrect":correct,
            "unresolved":unknown,"fallback":"evaluate the original pattern for every unresolved mask"}),
        )
    }
}

pub struct QueryOptions {
    pub questions: usize,
    pub rounds: Vec<usize>,
    pub allowed: Option<usize>,
    pub budget: usize,
}

pub fn query(view: &View, plan: &Plan, key: Key, options: QueryOptions) -> Result<Json> {
    let r = Reference::new(view, plan, &key)?;
    let n = r.bits.len();
    let max = r.answers.len() - 1;
    if options.allowed.is_some_and(|mask| mask > max) {
        return Err("read mask outside the assertion domain".into());
    }
    let learner = Bounds::learn(n, options.questions, |m| r.answers[m]);
    let audit = learner.audit(&r.answers, options.questions)?;
    let accepted: Vec<_> = r
        .answers
        .iter()
        .enumerate()
        .filter_map(|(x, &p)| p.then_some(x))
        .collect();
    let mut policies = vec![];
    if options.rounds.len() > 8 {
        return Err("at most eight batch searches".into());
    }
    for rounds in options.rounds {
        policies.push(batches(
            &r.answers,
            rounds,
            options.allowed.unwrap_or(max),
            options.budget,
        )?);
    }

    // Each use of a projected pattern has fresh private variables. A join
    // on all public keys preserves membership but squares witness counts.
    let joined = plan.clone().combine(Operator::Join, plan.clone())?;
    let second = view.evaluate(&joined).map_err(explain)?;
    let joint = second.keys.get(&key).map_or(0, Vec::len);
    let original = r.witnesses[max];
    if original.checked_mul(original) != Some(joint) {
        return Err("unexpected self-join multiplicity".into());
    }
    let probability = integer(accepted.len()) / integer(max + 1);
    // ReLU of the satisfied literals per minimal conjunction, clipped at
    // one across alternatives. Compare only a fully identified candidate.
    let relu = if audit["status"] == "verified" {
        let score = learner
            .yes
            .iter()
            .map(|m| 2usize.saturating_sub(m.count_ones() as usize))
            .sum::<usize>()
            .min(2);
        Some((integer(score) / integer(2)).to_string())
    } else {
        None
    };
    Ok(
        json!({"domain":"query","realization":"local finite oracle and policy replay only",
        "scope":"positive key membership on subsets of listed assertions, other facts fixed",
        "authority":"none","profile":view.profile.name(),"snapshot":view.identity(),"columns":plan.columns,
        "key":key.iter().map(|x|x.text()).collect::<Vec<_>>(),"bits":r.bits,
        "monotonicity":"positive pattern and profile, verified every one-bit extension",
        "worlds":max+1,"accepted":accepted,"witnesses":r.witnesses,"learning":audit,
        "reuse":{"mask":max,"one":original,"two":joint,"sameMembership":true,"preservesWitnesses":original==joint},
        "independentHalves":{"exact":probability.to_string(),"clippedRelu":relu},
        "policies":policies,"fallback":"evaluate the original pattern"}),
    )
}
