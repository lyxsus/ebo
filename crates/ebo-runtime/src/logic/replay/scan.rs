//! Establish that an excluded pattern has no match. A Horn proof cannot show
//! absence, so this small evaluator reads stated facts only. It refuses a
//! predicate that some rule could add, because a scan would miss those facts.
use super::{
    Result,
    lower::{Exclusion, GraphKind, GraphNode, Lowered, RowKind, RowNode, ViewNode},
    pick,
};
use crate::reason::Regime;
use ebo_kernel::{Atom, Term};
use oxrdf::vocab::rdf;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MAX_ROWS: usize = 1 << 20;
type Keys = BTreeSet<Vec<u32>>;

impl Lowered {
    /// Every combination of shared values that the excluded side matches.
    pub fn excluded<'a>(&self, e: &'a Exclusion) -> Result<&'a Keys> {
        e.found
            .get_or_init(|| {
                let rows = self.scan(&e.right, &mut { MAX_ROWS })?;
                Ok(rows.iter().map(|r| pick(r, &e.shared)).collect())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn stated(&self, node: &GraphNode, p: u32, out: &mut Vec<[u32; 3]>) -> Result<()> {
        match &node.kind {
            GraphKind::Source(i) => {
                out.extend(self.sources[*i].facts.iter().filter(|f| f[1] == p));
                Ok(())
            }
            GraphKind::Union(parts, _) => {
                for part in parts {
                    self.stated(part, p, out)?;
                }
                Ok(())
            }
            GraphKind::Concluded {
                view,
                policy,
                clauses,
                ..
            } => {
                let first = *clauses as usize;
                let adds = self.rules[first..first + policy.rules().len()]
                    .iter()
                    .any(|r| match r.head.terms[1] {
                        Term::Constant(c) => c == p,
                        Term::Slot(_) => true,
                    });
                if adds {
                    return Err(self.derivable(p));
                }
                self.visible(view, p, out)
            }
        }
    }

    fn visible(&self, view: &ViewNode, p: u32, out: &mut Vec<[u32; 3]>) -> Result<()> {
        let safe = match view.profile {
            Regime::None => true,
            Regime::Subclass => self.terms.value(p as usize).text() != rdf::TYPE.as_str(),
            Regime::Rdfs | Regime::OwlRl => false,
        };
        if !safe {
            return Err(self.derivable(p));
        }
        self.stated(&view.graph, p, out)
    }

    fn derivable(&self, p: u32) -> String {
        format!(
            "cannot replay an exclusion on {}, because a rule or profile may add such facts",
            self.terms.value(p as usize).text()
        )
    }

    fn scan(&self, node: &RowNode, budget: &mut usize) -> Result<Keys> {
        match &node.kind {
            RowKind::Leaf {
                view,
                variables,
                atoms,
                visible,
                ..
            } => self.join(view, variables.len(), atoms, visible, budget),
            RowKind::Project { input, slots, .. } => Ok(self
                .scan(input, budget)?
                .iter()
                .map(|r| pick(r, slots))
                .collect()),
            RowKind::Union([a, b], _) => {
                let order = positions(&b.columns, &node.columns);
                let mut out = self.scan(a, budget)?;
                out.extend(self.scan(b, budget)?.iter().map(|r| pick(r, &order)));
                Ok(out)
            }
            RowKind::Join([a, b], _) => {
                let common: Vec<_> = b
                    .columns
                    .iter()
                    .filter(|c| a.columns.contains(c))
                    .cloned()
                    .collect();
                let (left, right) = (
                    positions(&a.columns, &common),
                    positions(&b.columns, &common),
                );
                let extra: Vec<_> = (0..b.columns.len())
                    .filter(|i| !right.contains(i))
                    .collect();
                let other = self.scan(b, budget)?;
                let mut index = HashMap::<Vec<u32>, Vec<&Vec<u32>>>::new();
                for row in &other {
                    index.entry(pick(row, &right)).or_default().push(row);
                }
                let mut out = Keys::new();
                for row in self.scan(a, budget)? {
                    for partner in index.get(&pick(&row, &left)).into_iter().flatten() {
                        spend(budget)?;
                        out.insert([row.clone(), pick(partner, &extra)].concat());
                    }
                }
                Ok(out)
            }
            RowKind::Except {
                left,
                exclusion,
                shared,
                ..
            } => {
                let gone = self.excluded(&self.exclusions[*exclusion])?;
                let mut rows = self.scan(left, budget)?;
                rows.retain(|r| !gone.contains(&pick(r, shared)));
                Ok(rows)
            }
            RowKind::AtLeast {
                input,
                required,
                by,
                distinct,
                ..
            } => {
                let mut groups = BTreeMap::<Vec<u32>, BTreeSet<u32>>::new();
                for row in self.scan(input, budget)? {
                    groups
                        .entry(pick(&row, by))
                        .or_default()
                        .insert(row[*distinct]);
                }
                Ok(groups
                    .into_iter()
                    .filter(|(_, values)| values.len() >= *required)
                    .map(|(key, _)| key)
                    .collect())
            }
        }
    }

    fn join(
        &self,
        view: &ViewNode,
        width: usize,
        atoms: &[Atom],
        visible: &[usize],
        budget: &mut usize,
    ) -> Result<Keys> {
        let mut left = Vec::new();
        for a in atoms {
            let Term::Constant(p) = a.terms[1] else {
                unreachable!("patterns name their predicates")
            };
            let mut facts = Vec::new();
            self.visible(view, p, &mut facts)?;
            left.push((a.terms[0], a.terms[2], facts));
        }
        let mut rows = vec![vec![None; width]];
        let mut bound = vec![false; width];
        while !left.is_empty() {
            let fixed = |t: &Term| match t {
                Term::Constant(_) => true,
                Term::Slot(i) => bound[*i as usize],
            };
            // Prefer a connected pattern, then a small one.
            let next = (0..left.len())
                .min_by_key(|&i| {
                    let (s, o, facts) = &left[i];
                    (!(fixed(s) || fixed(o)), facts.len())
                })
                .unwrap();
            let (s, o, facts) = left.swap_remove(next);
            let known = (fixed(&s), fixed(&o));
            let mut index = HashMap::<(Option<u32>, Option<u32>), Vec<[u32; 3]>>::new();
            for f in facts {
                let key = (known.0.then_some(f[0]), known.1.then_some(f[2]));
                index.entry(key).or_default().push(f);
            }
            let mut grown = Vec::new();
            for row in rows {
                let value = |t: Term| match t {
                    Term::Constant(c) => Some(c),
                    Term::Slot(i) => row[i as usize],
                };
                for f in index.get(&(value(s), value(o))).into_iter().flatten() {
                    spend(budget)?;
                    let mut new = row.clone();
                    let mut bind = |t: Term, v: u32| match t {
                        Term::Constant(c) => c == v,
                        Term::Slot(i) => *new[i as usize].get_or_insert(v) == v,
                    };
                    if bind(s, f[0]) && bind(o, f[2]) {
                        grown.push(new);
                    }
                }
            }
            rows = grown;
            for t in [s, o] {
                if let Term::Slot(i) = t {
                    bound[i as usize] = true;
                }
            }
        }
        Ok(rows
            .iter()
            .map(|r| visible.iter().map(|&i| r[i].unwrap()).collect())
            .collect())
    }
}

fn spend(budget: &mut usize) -> Result<()> {
    *budget = budget
        .checked_sub(1)
        .ok_or("an excluded pattern has too many matches to scan")?;
    Ok(())
}

fn positions(columns: &[String], names: &[String]) -> Vec<usize> {
    names
        .iter()
        .map(|n| columns.iter().position(|c| c == n).unwrap())
        .collect()
}
