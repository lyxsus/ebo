//! Finite set-valued pattern operations. A key and its complete witnesses
//! are deliberately separate. No private variable can join across a boundary.
pub(crate) mod revision;
mod step;
mod table;
use crate::{
    Ground,
    types::{Contract, Status, Type},
};
use ebo_core::{Iri, Pattern};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
};
pub use step::{Absent, Group, Match, Matches, Step};
pub(crate) use step::{Checked, Shape};
pub use table::{Proofs, Row, Table};
use table::{align, number};

pub type Key = Vec<Ground>;
pub type Proof<S = Step> = Vec<S>;

/// Read stored proofs like those of a table.
pub fn listed<S>(proofs: &[Proof<S>]) -> impl ExactSizeIterator<Item = &[S]> {
    proofs.iter().map(Vec::as_slice)
}

/// This finite evaluator materializes assignments. Fail before expanding
/// an oversized product, never return a silently truncated proof or key set.
pub const MAX_PROOF_STEPS: usize = 1 << 20;
pub(crate) const PROOF_LIMIT: &str =
    "materialized evidence exceeds the M3 limit of 1048576 proof steps per operation";
fn charge(remaining: &mut usize, count: usize) -> Result<(), String> {
    *remaining = remaining.checked_sub(count).ok_or(PROOF_LIMIT)?;
    Ok(())
}
pub(crate) type Groups<S = Step> = BTreeMap<Ground, Vec<Proof<S>>>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Obligation {
    pub variable: String,
    pub value: Ground,
    pub class: String,
    pub status: Status,
    pub site: String,
    pub reason: String,
}

/// One distinct assertion with its original occurrences. Turtle has
/// one-based event numbers and Ebo supplies UTF-8 source byte ranges.
#[derive(Debug)]
pub struct Origin {
    pub source: Rc<str>,
    pub events: Vec<usize>,
    pub ranges: Vec<ebo_syntax::TextRange>,
    /// Set when the source graph holds the conclusions of a rule program.
    pub proof: Option<crate::logic::Justification>,
}

// The source label names one evaluation of a graph, and with it any proof.
impl PartialEq for Origin {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.events == other.events && self.ranges == other.ranges
    }
}
impl Eq for Origin {}

#[derive(Debug)]
pub struct Assertion {
    pub origins: Vec<Rc<Origin>>,
    pub triple: [Ground; 3],
    pub events: Vec<usize>,
    pub ranges: Vec<ebo_syntax::TextRange>,
}

/// Algebra can either carry snapshot-local traces or portable references
/// to indexed assignments. Grouping and absence obey the same rules for both.
pub(crate) trait Evidence: Clone {
    fn group(column: String, required: usize, groups: Groups<Self>) -> Self;
    fn absent(pattern: String, complete: Vec<Iri>) -> Self;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason<S = Step> {
    Missing,
    Count {
        column: String,
        required: usize,
        groups: Groups<S>,
    },
    Excluded {
        pattern: String,
        witnesses: Vec<Proof<S>>,
    },
    Incomplete {
        pattern: String,
        missing: Vec<Iri>,
    },
}

impl<S> Reason<S> {
    pub fn incomplete(&self) -> bool {
        matches!(self, Self::Incomplete { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Join,
    Union,
    Minus,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub columns: Vec<String>,
    pub label: String,
    pub(crate) op: Rc<Operation>,
}

#[derive(Debug)]
pub(crate) enum Operation {
    Leaf {
        pattern: Pattern,
        site: String,
        contracts: Vec<Contract>,
    },
    Project(Plan, Vec<usize>),
    Combine(Operator, Plan, Plan),
    AtLeast {
        input: Plan,
        required: usize,
        by: Vec<usize>,
        distinct: usize,
    },
}

pub(crate) fn indices(columns: &[String], names: &[String]) -> Result<Vec<usize>, String> {
    let mut seen = BTreeSet::new();
    names
        .iter()
        .map(|name| {
            if !seen.insert(name) {
                return Err(format!("duplicate output {name}"));
            }
            columns.iter().position(|s| s == name).ok_or_else(|| {
                format!("{name} is not a visible column of ({})", columns.join(", "))
            })
        })
        .collect()
}

pub(crate) fn select<T: Clone>(values: &[T], positions: &[usize]) -> Vec<T> {
    positions.iter().map(|&i| values[i].clone()).collect()
}

pub(crate) fn schema(
    op: Operator,
    left: &[String],
    right: &[String],
) -> Result<Vec<String>, String> {
    let mut out = left.to_vec();
    match op {
        Operator::Join => out.extend(right.iter().filter(|n| !left.contains(n)).cloned()),
        Operator::Union if left.len() != right.len() || !left.iter().all(|n| right.contains(n)) => {
            return Err(format!(
                "union needs matching column names ({} vs {})",
                left.join(", "),
                right.join(", ")
            ));
        }
        _ => (),
    }
    Ok(out)
}

impl Plan {
    /// Translate set-valued membership. Keep private variables below each projection.
    pub fn sparql(&self) -> Result<String, String> {
        use ebo_core::Port;
        let var = |s: &str| format!("?{}", s.trim_start_matches('?'));
        let cols = self
            .columns
            .iter()
            .map(|s| var(s))
            .collect::<Vec<_>>()
            .join(" ");
        if cols.is_empty() {
            return Err("expected a visible column".into());
        }
        let body = match self.op.as_ref() {
            Operation::Leaf {
                pattern, contracts, ..
            } if contracts.is_empty() => {
                let term = |x: &Port| match x {
                    Port::Slot(i) => Ok(var(&pattern.variables()[*i])),
                    Port::Constant(Ground::Iri(i)) => Ok(i.to_string()),
                    Port::Constant(Ground::Other(s)) if !s.starts_with("_:") => Ok(s.to_string()),
                    _ => Err("cannot translate scoped blank identity"),
                };
                let mut out = String::new();
                for a in pattern.atoms() {
                    out += &format!(
                        "{} {} {} . ",
                        term(&a.subject.value)?,
                        a.predicate.value,
                        term(&a.object.value)?
                    );
                }
                out
            }
            Operation::Project(input, _) => format!("{{ {} }}", input.sparql()?),
            Operation::Combine(op @ (Operator::Join | Operator::Union), a, b) => format!(
                "{{ {} }} {} {{ {} }}",
                a.sparql()?,
                if *op == Operator::Union { "UNION" } else { "" },
                b.sparql()?
            ),
            _ => return Err("SPARQL translation requires positive untyped membership".into()),
        };
        Ok(format!("SELECT DISTINCT {cols} WHERE {{ {body} }}"))
    }

    pub fn leaf(pattern: Pattern, site: String) -> Self {
        let contracts = pattern
            .columns()
            .iter()
            .filter_map(|c| {
                Some(Contract {
                    slot: c.slot.value,
                    site: site.clone(),
                    ty: Type::Class(c.hint.as_ref()?.value.clone()),
                })
            })
            .collect();
        Self::typed_leaf(pattern, site, contracts)
    }
    pub(crate) fn typed_leaf(pattern: Pattern, site: String, contracts: Vec<Contract>) -> Self {
        let columns = pattern.names().map(String::from).collect();
        Self {
            columns,
            label: site.clone(),
            op: Rc::new(Operation::Leaf {
                pattern,
                site,
                contracts,
            }),
        }
    }
    pub fn project(self, columns: Vec<String>) -> Result<Self, String> {
        let slots = indices(&self.columns, &columns)?;
        Ok(Self {
            columns,
            label: self.label.clone(),
            op: Rc::new(Operation::Project(self, slots)),
        })
    }
    pub fn combine(self, op: Operator, rhs: Self) -> Result<Self, String> {
        let columns = schema(op, &self.columns, &rhs.columns)?;
        let label = format!("({} {op:?} {})", self.label, rhs.label);
        Ok(Self {
            columns,
            label,
            op: Rc::new(Operation::Combine(op, self, rhs)),
        })
    }
    pub fn at_least(
        self,
        required: usize,
        columns: Vec<String>,
        column: &str,
    ) -> Result<Self, String> {
        if required == 0 {
            return Err("atLeast requires a positive threshold for an observed group".into());
        }
        let by = indices(&self.columns, &columns)?;
        let distinct = indices(&self.columns, &[column.into()])?[0];
        Ok(Self {
            columns,
            label: "atLeast".into(),
            op: Rc::new(Operation::AtLeast {
                input: self,
                required,
                by,
                distinct,
            }),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Rows<S = Step> {
    pub columns: Vec<String>,
    pub keys: Table<S>,
    pub rejected: BTreeMap<Key, Reason<S>>,
    pub(crate) predicates: BTreeSet<Iri>,
    pub(crate) fallback: Reason<S>,
}

impl<S> Rows<S> {
    pub(crate) fn new(columns: Vec<String>) -> Self {
        Self {
            keys: Table::new(Rc::default(), columns.len()),
            columns,
            rejected: BTreeMap::new(),
            predicates: BTreeSet::new(),
            fallback: Reason::Missing,
        }
    }

    pub fn witness_count(&self) -> usize {
        self.keys.proofs()
    }
}

impl Rows {
    /// Unestablished signature promises on the surviving assignments.
    /// Grouping and projection hide columns, never their obligations.
    pub fn unproven(&self) -> BTreeSet<&Obligation> {
        let mut out = BTreeSet::new();
        self.visit_checked(|body| out.extend(body.unproven()));
        out
    }

    /// Visit the supporting matches once, including witnesses under a grouping.
    pub fn visit_bodies<'a>(&'a self, visit: impl FnMut(Match<'a>)) {
        self.visit(|_| true, visit);
    }

    /// Visit just the matches with type checks. A check stays alongside the
    /// atoms that produced its value.
    pub fn visit_checked<'a>(&'a self, visit: impl FnMut(Match<'a>)) {
        self.visit(Matches::has_checks, visit);
    }

    fn visit<'a>(&'a self, wanted: fn(&Matches) -> bool, mut visit: impl FnMut(Match<'a>)) {
        fn walk<'a>(
            steps: &'a [Step],
            wanted: fn(&Matches) -> bool,
            seen: &mut HashSet<(*const (), u32)>,
            visit: &mut impl FnMut(Match<'a>),
        ) {
            for step in steps {
                match step {
                    Step::Body { matches, row } if wanted(matches) => {
                        if seen.insert(step.id()) {
                            visit(matches.at(*row));
                        }
                    }
                    Step::Group(group) if seen.insert(step.id()) => {
                        for steps in group.groups.values().flatten() {
                            walk(steps, wanted, seen, visit);
                        }
                    }
                    _ => (),
                }
            }
        }
        walk(self.keys.steps(), wanted, &mut HashSet::new(), &mut visit);
    }

    /// For already materialized finite key sets, difference compares the
    /// observed keys. Pattern anti-joins use a separate snapshot contract.
    pub fn combine(&self, op: Operator, other: &Rows) -> Result<Self, String> {
        self.combine_with(op, other, "rows", None)
    }
}

/// One term per column. An open column matches every value.
pub type Selection = [Option<Ground>];

fn matches<'a>(key: impl IntoIterator<Item = &'a Ground>, selection: &Selection) -> bool {
    key.into_iter()
        .zip(selection)
        .all(|(term, want)| want.as_ref().is_none_or(|w| w == term))
}

impl<S: Clone> Rows<S> {
    /// Every row that agrees with the chosen columns, in key order.
    pub fn matching<'a>(
        &'a self,
        selection: &'a Selection,
    ) -> impl Iterator<Item = (Row<'a>, Proofs<'a, S>)> {
        self.keys
            .iter()
            .filter(move |(key, _)| matches(key.iter(), selection))
    }

    /// Whether an unresolved exclusion could still add a matching row.
    pub fn open(&self, selection: &Selection) -> bool {
        self.rejected
            .iter()
            .any(|(key, reason)| reason.incomplete() && matches(key, selection))
    }

    pub fn reason(&self, key: &[Ground]) -> Option<&Reason<S>> {
        (!self.keys.contains_key(key)).then(|| self.rejected.get(key).unwrap_or(&self.fallback))
    }

    pub fn project(&self, names: &[String]) -> Result<Self, String> {
        Ok(self.hide(&indices(&self.columns, names)?))
    }

    pub(crate) fn hide(&self, slots: &[usize]) -> Self {
        let mut out = Self::new(select(&self.columns, slots));
        out.predicates = self.predicates.clone();
        let mut cells = Vec::with_capacity(self.keys.len() * slots.len());
        let mut sources = Vec::with_capacity(self.keys.len());
        for i in 0..self.keys.len() {
            let row = self.keys.cells(i);
            cells.extend(slots.iter().map(|&slot| row[slot]));
            sources.push((&self.keys, number(i)));
        }
        let terms = self.keys.terms().clone();
        out.keys = Table::gathered(terms, slots.len(), &cells, &sources);
        for (key, reason) in &self.rejected {
            let projected = select(key, slots);
            if !out.keys.contains_key(&projected) {
                out.reject(projected, reason.clone());
            }
        }
        out
    }

    fn reject(&mut self, key: Key, reason: Reason<S>) {
        // One unresolved alternative suffices to keep a projected key open.
        if reason.incomplete() || !self.rejected.contains_key(&key) {
            self.rejected.insert(key, reason);
        }
    }

    pub(crate) fn group(&self, required: usize, by: &[usize], distinct: usize) -> Self
    where
        S: Evidence,
    {
        let mut out = Self::new(select(&self.columns, by));
        out.predicates = self.predicates.clone();
        let column = self.columns[distinct].clone();
        out.keys = Table::new(self.keys.terms().clone(), by.len());
        let cells: Vec<_> = (0..self.keys.len())
            .flat_map(|i| by.iter().map(move |&slot| self.keys.cells(i)[slot]))
            .collect();
        let row = |i: u32| &cells[i as usize * by.len()..][..by.len()];
        let order = table::sorted(&cells, by.len(), self.keys.len());
        for members in order.chunk_by(|&a, &b| row(a) == row(b)) {
            let mut groups = Groups::<S>::new();
            for &i in members {
                groups
                    .entry(self.keys.key(i as usize)[distinct].clone())
                    .or_default()
                    .extend(self.keys.value(i as usize).to_vec());
            }
            if groups.len() >= required {
                out.keys.open(row(members[0]).iter().copied());
                out.keys.prove([S::group(column.clone(), required, groups)]);
            } else {
                let key = select(&self.keys.key(members[0] as usize).to_vec(), by);
                out.reject(
                    key,
                    Reason::Count {
                        column: column.clone(),
                        required,
                        groups,
                    },
                );
            }
        }
        for (key, reason) in &self.rejected {
            let group = select(key, by);
            if reason.incomplete() && !out.keys.contains_key(&group) {
                out.reject(group, reason.clone());
            }
        }
        out.fallback = Reason::Count {
            column,
            required,
            groups: Groups::new(),
        };
        out
    }

    pub(crate) fn combine_with(
        &self,
        op: Operator,
        other: &Self,
        label: &str,
        complete: Option<&BTreeSet<Iri>>,
    ) -> Result<Self, String>
    where
        S: Evidence,
    {
        let mut remaining = MAX_PROOF_STEPS;
        let mut out = Self::new(schema(op, &self.columns, &other.columns)?);
        out.predicates = self.predicates.union(&other.predicates).cloned().collect();
        let (terms, ours, theirs) = align(self.keys.terms(), other.keys.terms());
        if op == Operator::Union {
            charge(&mut remaining, self.keys.steps().len())?;
            charge(&mut remaining, other.keys.steps().len())?;
            let order = indices(&other.columns, &self.columns)?;
            let mut cells = Vec::with_capacity((self.keys.len() + other.keys.len()) * order.len());
            let mut sources = Vec::with_capacity(self.keys.len() + other.keys.len());
            for i in 0..self.keys.len() {
                cells.extend(self.keys.cells(i).iter().map(|&c| ours[c as usize]));
                sources.push((&self.keys, number(i)));
            }
            for i in 0..other.keys.len() {
                let row = other.keys.cells(i);
                cells.extend(order.iter().map(|&slot| theirs[row[slot] as usize]));
                sources.push((&other.keys, number(i)));
            }
            out.keys = Table::gathered(terms, order.len(), &cells, &sources);
            out.rejected = self.rejected.clone();
            for (key, reason) in &other.rejected {
                out.reject(select(key, &order), reason.clone());
            }
            out.settle();
            return Ok(out);
        }
        let shared: Vec<_> = other
            .columns
            .iter()
            .filter(|c| self.columns.contains(c))
            .cloned()
            .collect();
        let left = indices(&self.columns, &shared)?;
        let right = indices(&other.columns, &shared)?;
        let extra: Vec<_> = (0..other.columns.len())
            .filter(|i| !right.contains(i))
            .collect();
        // The rows of `other` by their shared cells, each group in key order.
        let mut index = HashMap::<Box<[u32]>, Vec<u32>>::new();
        let mut common = Vec::with_capacity(shared.len());
        for i in 0..other.keys.len() {
            let row = other.keys.cells(i);
            common.clear();
            common.extend(right.iter().map(|&slot| theirs[row[slot] as usize]));
            match index.get_mut(common.as_slice()) {
                Some(rows) => rows.push(number(i)),
                None => {
                    index.insert(common.as_slice().into(), vec![number(i)]);
                }
            }
        }
        // Rejected keys are not in the tables, so look their terms up.
        let numbered = |key: &[Ground]| {
            key.iter()
                .map(|term| terms.binary_search(term).ok().map(number))
                .collect::<Option<Vec<_>>>()
        };
        let partners = |key: &[Ground]| {
            index
                .get(numbered(key)?.as_slice())
                .map(|rows| rows.as_slice())
        };

        let mut open = HashMap::<Key, Vec<_>>::new();
        for (key, reason) in &other.rejected {
            if reason.incomplete() {
                open.entry(select(key, &right))
                    .or_default()
                    .push((key, reason));
            }
        }
        out.keys = Table::new(terms.clone(), out.columns.len());
        if op == Operator::Minus {
            let missing: Vec<_> = complete
                .map(|closed| other.predicates.difference(closed).cloned().collect())
                .unwrap_or_default();
            let absent = complete
                .map(|_| S::absent(label.into(), other.predicates.iter().cloned().collect()));
            let mut excluded = |rows: &[u32]| {
                let proofs = rows.iter().map(|&i| other.keys.value(i as usize));
                for proofs in proofs.clone() {
                    charge(&mut remaining, proofs.steps().len())?;
                }
                Ok::<_, String>(Reason::Excluded {
                    pattern: label.into(),
                    witnesses: proofs.flat_map(Proofs::to_vec).collect(),
                })
            };
            let gap = |common: &Key| {
                if !missing.is_empty() {
                    return Some(Reason::Incomplete {
                        pattern: label.into(),
                        missing: missing.clone(),
                    });
                }
                open.get(common).map(|unknown| unknown[0].1.clone())
            };
            let mut kept = 0;
            for i in 0..self.keys.len() {
                let row = self.keys.cells(i);
                common.clear();
                common.extend(left.iter().map(|&slot| ours[row[slot] as usize]));
                let reason = if let Some(conflicts) = index.get(common.as_slice()) {
                    Some(excluded(conflicts)?)
                } else if missing.is_empty() && open.is_empty() {
                    None
                } else {
                    gap(&select(&self.keys.key(i).to_vec(), &left))
                };
                if let Some(reason) = reason {
                    out.reject(self.keys.key(i).to_vec(), reason);
                    continue;
                }
                let proofs = self.keys.value(i);
                kept += proofs.steps().len();
                if absent.is_some() {
                    kept += proofs.len();
                }
                out.keys.open(row.iter().map(|&c| ours[c as usize]));
                for proof in proofs.iter() {
                    out.keys.prove(proof.iter().chain(absent.as_ref()).cloned());
                }
            }
            // A positive conflict is decisive even if an earlier exclusion
            // was undecidable. Never publish a key on the basis of a gap.
            for (key, previous) in &self.rejected {
                let reason = match partners(&select(key, &left)) {
                    Some(conflicts) if previous.incomplete() => excluded(conflicts)?,
                    _ => previous.clone(),
                };
                out.reject(key.clone(), reason);
            }
            charge(&mut remaining, kept)?;
            return Ok(out);
        }

        let extend = |key: &Key, partner: &Key| {
            let mut joined = key.clone();
            joined.extend(select(partner, &extra));
            joined
        };
        // Join the lower bounds for definite membership. Join every
        // compatible unresolved alternative for the remaining possibilities.
        // Extending keys in order by partners in order gives keys in order.
        for i in 0..self.keys.len() {
            let row = self.keys.cells(i);
            common.clear();
            common.extend(left.iter().map(|&slot| ours[row[slot] as usize]));
            let matches = index.get(common.as_slice());
            let mut possible = false;
            if !open.is_empty() {
                let key = self.keys.key(i).to_vec();
                if let Some(partners) = open.get(&select(&key, &left)) {
                    possible = true;
                    for (partner, reason) in partners {
                        out.reject(extend(&key, partner), (*reason).clone());
                    }
                }
            }
            if let Some(partners) = matches {
                let proofs = self.keys.value(i);
                for &partner in partners {
                    let others = other.keys.value(partner as usize);
                    charge(
                        &mut remaining,
                        proofs.steps().len().saturating_mul(others.len()),
                    )?;
                    charge(
                        &mut remaining,
                        others.steps().len().saturating_mul(proofs.len()),
                    )?;
                    let fresh = other.keys.cells(partner as usize);
                    let kept = row.iter().map(|&c| ours[c as usize]);
                    out.keys
                        .open(kept.chain(extra.iter().map(|&slot| theirs[fresh[slot] as usize])));
                    for l in proofs.iter() {
                        for r in others.iter() {
                            out.keys.prove(l.iter().chain(r).cloned());
                        }
                    }
                }
            } else if extra.is_empty() && !possible {
                let key = self.keys.key(i).to_vec();
                let reason = other.reason(&select(&key, &left)).unwrap().clone();
                out.reject(key, reason);
            }
        }
        for (key, reason) in &self.rejected {
            let common = select(key, &left);
            let matches = partners(&common);
            let possible = open.get(&common);
            if let Some(partners) = matches {
                for &partner in partners {
                    let partner = other.keys.key(partner as usize).to_vec();
                    out.reject(extend(key, &partner), reason.clone());
                }
            } else if extra.is_empty() && possible.is_none() {
                let cause = if reason.incomplete() {
                    other.reason(&common).unwrap()
                } else {
                    reason
                };
                out.reject(key.clone(), cause.clone());
            }
            if reason.incomplete()
                && let Some(partners) = possible
            {
                for (partner, _) in partners {
                    out.reject(extend(key, partner), reason.clone());
                }
            }
        }
        // When the right input is the candidate pool, keep left-hand
        // failures (including the implicit zero-count of an unseen group).
        if left.len() == self.columns.len() {
            let order = indices(&other.columns, &self.columns)?;
            let all = indices(&other.columns, &out.columns)?;
            for partner in other.keys.keys() {
                let partner = partner.to_vec();
                if let Some(reason) = self.reason(&select(&partner, &order)) {
                    out.reject(select(&partner, &all), reason.clone());
                }
            }
        }
        out.settle();
        Ok(out)
    }

    /// A proof decides a key whatever another branch left open.
    fn settle(&mut self) {
        let keys = &self.keys;
        self.rejected.retain(|key, _| !keys.contains_key(key));
    }

    pub(crate) fn trimmed(mut self) -> Self {
        self.keys = self.keys.trimmed();
        self
    }
}
