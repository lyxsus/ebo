//! Finite binary relations. The middle axis is an RDF term, never its
//! position in an ordered result. Evidence is combined before projection.
use crate::{
    Ground,
    algebra::{Key, MAX_PROOF_STEPS, Operation, Operator, Plan, Proof, Proofs, Rows, Step},
    types::Type,
    view::View,
};
use ebo_core::Iri;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug)]
pub(crate) enum Op {
    Edge(Iri),
    Pattern(Plan),
    Reverse(Rc<Relation>),
    Then(Rc<Relation>, Rc<Relation>),
    Reach {
        input: Rc<Relation>,
        reflexive: bool,
        carrier: Option<BTreeSet<Ground>>,
    },
}

#[derive(Clone, Debug)]
pub struct Relation {
    pub(crate) op: Op,
    pub label: String,
    pub axes: [Option<Type>; 2],
    pub predicates: BTreeSet<Iri>,
    positive: bool,
    depth: usize,
}

fn align(a: &Option<Type>, b: &Option<Type>) -> Result<()> {
    if let (Some(x), Some(y)) = (a, b)
        && x != y
        && !matches!(x, Type::Primitive("Term"))
        && !matches!(y, Type::Primitive("Term"))
    {
        return Err(format!(
            "incompatible relationship axes {x} and {y}. Use an explicit alignment"
        ));
    }
    Ok(())
}

fn inspect(
    plan: &Plan,
    preds: &mut BTreeSet<Iri>,
    depth: usize,
) -> Result<(Vec<Option<Type>>, bool)> {
    if depth > 80 {
        return Err("relationship pattern exceeds the depth limit".into());
    }
    Ok(match plan.op.as_ref() {
        Operation::Leaf {
            pattern, contracts, ..
        } => {
            preds.extend(pattern.atoms().iter().map(|a| a.predicate.value.clone()));
            (
                pattern
                    .columns()
                    .iter()
                    .map(|col| {
                        contracts
                            .iter()
                            .find(|c| c.slot == col.slot.value)
                            .map(|c| c.ty.clone())
                    })
                    .collect(),
                true,
            )
        }
        Operation::Project(input, idx) | Operation::AtLeast { input, by: idx, .. } => {
            let (columns, positive) = inspect(input, preds, depth + 1)?;
            (idx.iter().map(|&i| columns[i].clone()).collect(), positive)
        }
        Operation::Combine(op, a, b) => {
            let (left, lpos) = inspect(a, preds, depth + 1)?;
            let (right, rpos) = inspect(b, preds, depth + 1)?;
            let cols = plan
                .columns
                .iter()
                .map(|name| {
                    let x = a
                        .columns
                        .iter()
                        .position(|k| k == name)
                        .and_then(|i| left[i].clone());
                    let y = b
                        .columns
                        .iter()
                        .position(|k| k == name)
                        .and_then(|i| right[i].clone());
                    match op {
                        Operator::Minus => x,
                        Operator::Union if x != y => None,
                        _ => x.or(y),
                    }
                })
                .collect();
            (cols, lpos && rpos && *op != Operator::Minus)
        }
    })
}

impl Relation {
    pub fn edge(predicate: Iri, axes: [Option<Type>; 2]) -> Self {
        Self {
            op: Op::Edge(predicate.clone()),
            label: predicate.as_str().to_owned(),
            axes,
            predicates: [predicate].into(),
            positive: true,
            depth: 1,
        }
    }
    pub fn direct(&self) -> Option<&Iri> {
        match &self.op {
            Op::Edge(p) => Some(p),
            _ => None,
        }
    }
    pub fn pattern(plan: Plan) -> Result<Self> {
        if plan.columns.len() != 2 {
            return Err(format!(
                "expected a binary pattern, got {} output columns",
                plan.columns.len()
            ));
        }
        let mut predicates = BTreeSet::new();
        let (axes, positive) = inspect(&plan, &mut predicates, 0)?;
        Ok(Self {
            label: plan.label.clone(),
            op: Op::Pattern(plan),
            axes: axes.try_into().map_err(|_| "binary axis mismatch")?,
            predicates,
            positive,
            depth: 1,
        })
    }
    fn bounded(self) -> Result<Rc<Self>> {
        if self.depth > 80 || self.label.len() > 65536 {
            return Err("relationship exceeds the composition limit".into());
        }
        Ok(Rc::new(self))
    }
    pub fn then(self: &Rc<Self>, rhs: &Rc<Self>) -> Result<Rc<Self>> {
        align(&self.axes[1], &rhs.axes[0])?;
        Self {
            op: Op::Then(self.clone(), rhs.clone()),
            label: format!("({} @ {})", self.label, rhs.label),
            axes: [self.axes[0].clone(), rhs.axes[1].clone()],
            positive: self.positive && rhs.positive,
            predicates: self.predicates.union(&rhs.predicates).cloned().collect(),
            depth: self.depth.max(rhs.depth) + 1,
        }
        .bounded()
    }
    pub fn transpose(self: &Rc<Self>) -> Result<Rc<Self>> {
        if let Op::Reverse(input) = &self.op {
            return Ok(input.clone());
        }
        Self {
            op: Op::Reverse(self.clone()),
            label: format!("transpose({})", self.label),
            axes: [self.axes[1].clone(), self.axes[0].clone()],
            predicates: self.predicates.clone(),
            positive: self.positive,
            depth: self.depth + 1,
        }
        .bounded()
    }
    pub fn reach(
        self: &Rc<Self>,
        reflexive: bool,
        carrier: Option<BTreeSet<Ground>>,
    ) -> Result<Rc<Self>> {
        align(&self.axes[0], &self.axes[1])?;
        if !self.positive {
            return Err("recursive reachability requires a positive finite relationship".into());
        }
        let name = if reflexive { "closure" } else { "transitive" };
        Self {
            op: Op::Reach {
                input: self.clone(),
                reflexive,
                carrier,
            },
            label: format!("{name}({})", self.label),
            axes: self.axes.clone(),
            predicates: self.predicates.clone(),
            positive: true,
            depth: self.depth + 1,
        }
        .bounded()
    }
    pub fn evaluate(&self, view: &View, starts: Option<&BTreeSet<Ground>>) -> Result<Rows> {
        let mut budget = MAX_PROOF_STEPS;
        self.rows(view, starts, &mut budget)
    }
    fn rows(
        &self,
        view: &View,
        starts: Option<&BTreeSet<Ground>>,
        budget: &mut usize,
    ) -> Result<Rows> {
        let wanted = |x: &Ground| starts.is_none_or(|set| set.contains(x));
        let mut out = Rows::new(vec!["?source".into(), "?target".into()]);
        out.predicates = self.predicates.clone();
        let mut keys = BTreeMap::<Key, Vec<Proof>>::new();
        match &self.op {
            Op::Edge(p) => {
                let names = [("?source", 0), ("?target", 2)];
                let mut edges = Vec::new();
                let mut add = |edge| -> Result<()> {
                    charge(budget, 1)?;
                    edges.push(edge);
                    Ok(())
                };
                if let Some(starts) = starts {
                    for s in starts {
                        view.edges(Some(s), p.as_str(), None)
                            .try_for_each(&mut add)?;
                    }
                } else {
                    view.edges(None, p.as_str(), None).try_for_each(&mut add)?;
                }
                let facts = edges.iter().map(|&(id, _)| id as u32).collect();
                let mut matches = view.facts_as(&self.label, &names, facts);
                if self.axes.iter().any(Option::is_some) {
                    for (_, fact) in &edges {
                        let mut checks = Vec::new();
                        for ((name, at), axis) in names.into_iter().zip(&self.axes) {
                            let Some(ty) = axis else { continue };
                            let term = &fact.triple[at];
                            let check = ty
                                .check(Some(view), Some(term), "RDF term", name, self.label.clone())
                                .map_err(|e| e.message)?;
                            if check.status != crate::types::Status::Established {
                                return Err(format!(
                                    "unproven {name} axis {ty} for {}",
                                    term.text()
                                ));
                            }
                            checks.push(check);
                        }
                        matches.check((checks, Vec::new()));
                    }
                }
                let matches = Rc::new(matches);
                for (row, (_, fact)) in (0..).zip(edges) {
                    let [s, _, o] = fact.triple;
                    let step = Step::Body {
                        matches: matches.clone(),
                        row,
                    };
                    keys.insert(vec![s.clone(), o.clone()], vec![vec![step]]);
                }
            }
            Op::Pattern(plan) => {
                let rows = view.evaluate(plan).map_err(|e| e.message)?;
                if !rows.unproven().is_empty() {
                    return Err("unproven binary pattern contracts".into());
                }
                for (terms, proofs) in &rows.keys {
                    if wanted(&terms[0]) {
                        charge(budget, proofs.steps().len())?;
                        keys.insert(terms.to_vec(), proofs.to_vec());
                    }
                }
            }
            Op::Reverse(input) => {
                for (key, proofs) in &input.rows(view, None, budget)?.keys {
                    if wanted(&key[1]) {
                        keys.insert(vec![key[1].clone(), key[0].clone()], proofs.to_vec());
                    }
                }
            }
            Op::Then(a, b) => {
                let left = a.rows(view, starts, budget)?;
                let mid = left.keys.keys().map(|k| k[1].clone()).collect();
                let right = b.rows(view, Some(&mid), budget)?;
                let index = index(&right);
                for (key, proofs) in &left.keys {
                    if let Some(options) = index.get(&key[1]) {
                        for &(last, matches) in options {
                            let out = keys.entry(vec![key[0].clone(), last.clone()]).or_default();
                            product(proofs.iter(), matches, out, budget)?;
                        }
                    }
                }
            }
            Op::Reach {
                input,
                reflexive,
                carrier,
            } => {
                let base = input.rows(view, None, budget)?;
                super::reach::expand(
                    view,
                    &base,
                    starts,
                    *reflexive,
                    carrier.as_ref(),
                    &mut keys,
                    budget,
                )?;
            }
        }
        out.keys = keys.into();
        Ok(out)
    }
}

pub(super) type Index<'a> = BTreeMap<&'a Ground, Vec<(&'a Ground, Proofs<'a, Step>)>>;
pub(super) fn index(rows: &Rows) -> Index<'_> {
    let mut index = Index::new();
    for (k, proofs) in &rows.keys {
        index.entry(k.at(0)).or_default().push((k.at(1), proofs))
    }
    index
}
pub(super) fn charge(budget: &mut usize, n: usize) -> Result<()> {
    *budget = budget
        .checked_sub(n.max(1))
        .ok_or("relationship proof budget exhausted")?;
    Ok(())
}
pub(super) fn product<'a>(
    left: impl IntoIterator<Item = &'a [Step]>,
    right: Proofs<Step>,
    out: &mut Vec<Proof>,
    budget: &mut usize,
) -> Result<()> {
    for a in left {
        for b in right.iter() {
            charge(budget, a.len() + b.len())?;
            out.push(a.iter().chain(b).cloned().collect())
        }
    }
    Ok(())
}
