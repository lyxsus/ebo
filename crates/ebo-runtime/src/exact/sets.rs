//! An inductive definition is a monotone map on sets of RDF terms.
//! An equation over the same map asks for all fixed points instead.
use super::{Atom, Budget, Expr, Op, Result, exhausted, invalid, unsupported};
use crate::{Ground, reason::Trace};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

type Set = BTreeSet<Ground>;
type Front = BTreeMap<Ground, Vec<Support>>;

#[derive(Debug, Clone)]
pub struct Support {
    pub source: String,
    pub predicate: String,
    pub from: Ground,
    pub to: Ground,
    pub evidence: Vec<Trace>,
}

#[derive(Debug)]
pub(crate) struct Relation {
    pub source: String,
    pub label: String,
    pub outgoing: BTreeMap<Ground, BTreeMap<Ground, Vec<Trace>>>,
}
impl PartialEq for Relation {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Eq for Relation {}

impl Relation {
    pub fn image(&self, nodes: &Set) -> Set {
        nodes
            .iter()
            .filter_map(|a| self.outgoing.get(a))
            .flat_map(|m| m.keys().cloned())
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct Round {
    pub added: Vec<Ground>,
    pub supports: BTreeMap<Ground, Vec<Support>>,
}

#[derive(Debug, Clone)]
pub struct Fixed {
    pub body: Expr,
    pub values: Set,
    pub rounds: Vec<Round>,
}

// Check the grammar of a positive definition before running even one step.
// In particular, observing growth for a few rounds cannot prove monotonicity.
fn carrier(expr: &Expr, var: &str, scope: &mut Set, guarded: bool, least: bool) -> Result<()> {
    match expr.op() {
        Op::Var(s) if s == var && (guarded || least) => Ok(()),
        Op::Value(Atom::Set(s)) => {
            scope.extend(s.iter().cloned());
            Ok(())
        }
        Op::Union | Op::Next(_) => {
            if let Op::Next(r) = expr.op() {
                for (u, edges) in &r.outgoing {
                    scope.insert(u.clone());
                    scope.extend(edges.keys().cloned())
                }
            }
            for x in expr.args() {
                carrier(
                    x,
                    var,
                    scope,
                    guarded || matches!(expr.op(), Op::Next(_)),
                    least,
                )?
            }
            Ok(())
        }
        _ => Err(unsupported(
            "expected a positive set expression of constants, union and successors over a fixed graph",
        )),
    }
}

pub(super) fn equation(goal: &Expr) -> Option<Result<(String, Set)>> {
    if goal.op() != &Op::Eq {
        return None;
    }
    for (p, b) in [(0, 1), (1, 0)] {
        let (var, body) = (&goal.args()[p], &goal.args()[b]);
        if let Some(name) = var.var()
            && matches!(body.op(), Op::Next(_) | Op::Union | Op::Value(Atom::Set(_)))
        {
            let mut set = Set::new();
            return Some(carrier(body, name, &mut set, false, false).map(|()| (name.into(), set)));
        }
    }
    None
}

fn apply(
    e: &Expr,
    input: &Set,
    memo: &mut HashMap<usize, Rc<Front>>,
    budget: &mut Budget,
) -> Result<Rc<Front>> {
    if let Some(rows) = memo.get(&e.id()) {
        return Ok(rows.clone());
    }
    budget.spend(1)?;
    let entries = match e.op() {
        Op::Value(Atom::Set(s)) => s.iter().cloned().map(|x| (x, vec![])).collect(),
        Op::Var(_) => input.iter().cloned().map(|x| (x, vec![])).collect(),
        Op::Union => {
            let mut rows = Front::new();
            for arg in e.args() {
                let r = apply(arg, input, memo, budget)?;
                for (k, path) in r.iter() {
                    budget.spend(path.len() + 1)?;
                    rows.entry(k.clone()).or_insert_with(|| path.clone());
                }
            }
            rows
        }
        Op::Next(relation) => {
            let mut rows = Front::new();
            let sources = apply(&e.args()[0], input, memo, budget)?;
            for (from, prior) in sources.iter() {
                let Some(edges) = relation.outgoing.get(from) else {
                    continue;
                };
                for (to, proofs) in edges {
                    budget.spend(1)?;
                    if !rows.contains_key(to) {
                        budget.spend(prior.len() + proofs.len())?;
                        let mut path = prior.clone();
                        path.push(Support {
                            source: relation.source.clone(),
                            predicate: relation.label.clone(),
                            from: from.clone(),
                            to: to.clone(),
                            evidence: proofs.clone(),
                        });
                        rows.insert(to.clone(), path);
                    }
                }
            }
            rows
        }
        _ => return Err(invalid("unexpected recursive operation")),
    };
    budget.spend(entries.len())?;
    let result = Rc::new(entries);
    memo.insert(e.id(), result.clone());
    Ok(result)
}
impl Fixed {
    pub(crate) fn least(body: Expr, variable: &str, limit: usize) -> Result<Self> {
        let mut scope = Set::new();
        carrier(&body, variable, &mut scope, false, true)?;
        let mut values = Set::new();
        let mut rounds = vec![];
        let mut work = Budget { left: 1 << 20 };
        for _ in 0..limit {
            let rows = apply(&body, &values, &mut HashMap::new(), &mut work)?;
            let supports: Front = rows
                .iter()
                .filter(|(k, _)| !values.contains(*k))
                .map(|(k, p)| (k.clone(), p.clone()))
                .collect();
            if supports.is_empty() {
                return Ok(Self {
                    body,
                    values,
                    rounds,
                });
            }
            values.extend(supports.keys().cloned());
            rounds.push(Round {
                added: supports.keys().cloned().collect(),
                supports,
            });
        }
        Err(exhausted(
            "fixed point did not stabilize within the round budget",
        ))
    }
}
