//! Finite set-valued pattern operations. A key and its complete witnesses
//! are deliberately separate. No private variable can join across a boundary.
pub(crate) mod revision;
use crate::{
    Ground,
    types::{Check, Contract, Status, Type},
};
use ebo_core::{Iri, Pattern};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

pub type Key = Vec<Ground>;
pub type Proof<S = Step> = Vec<Rc<S>>;

/// This finite evaluator materializes assignments. Fail before expanding
/// an oversized product, never return a silently truncated proof or key set.
pub const MAX_PROOF_STEPS: usize = 1 << 20;
pub(crate) const PROOF_LIMIT: &str =
    "materialized evidence exceeds the M3 limit of 1048576 proof steps per operation";
fn charge(remaining: &mut usize, count: usize) -> Result<(), String> {
    *remaining = remaining.checked_sub(count).ok_or(PROOF_LIMIT)?;
    Ok(())
}
pub(crate) fn steps<S>(proofs: &[Proof<S>]) -> usize {
    proofs.iter().map(Vec::len).sum()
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

#[derive(Debug, Clone)]
pub enum Step {
    Body {
        site: String,
        snapshot: Rc<str>,
        terms: BTreeMap<String, Ground>,
        paths: Vec<Vec<Rc<Assertion>>>,
        derivations: Vec<crate::reason::Trace>,
        checks: Vec<Check>,
        unproven: Vec<Obligation>,
    },
    Group {
        column: String,
        required: usize,
        groups: Groups,
    },
    Absent {
        pattern: String,
        complete: Vec<Iri>,
    },
}

/// Algebra can either carry snapshot-local traces or portable references
/// to indexed assignments. Grouping and absence obey the same rules for both.
pub(crate) trait Evidence: Sized {
    fn group(column: String, required: usize, groups: Groups<Self>) -> Self;
    fn absent(pattern: String, complete: Vec<Iri>) -> Self;
}

impl Evidence for Step {
    fn group(column: String, required: usize, groups: Groups<Self>) -> Self {
        Self::Group {
            column,
            required,
            groups,
        }
    }
    fn absent(pattern: String, complete: Vec<Iri>) -> Self {
        Self::Absent { pattern, complete }
    }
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
    pub keys: BTreeMap<Key, Vec<Proof<S>>>,
    pub rejected: BTreeMap<Key, Reason<S>>,
    pub(crate) predicates: BTreeSet<Iri>,
    pub(crate) fallback: Reason<S>,
}

impl<S> Rows<S> {
    pub(crate) fn new(columns: Vec<String>) -> Self {
        Self {
            columns,
            keys: BTreeMap::new(),
            rejected: BTreeMap::new(),
            predicates: BTreeSet::new(),
            fallback: Reason::Missing,
        }
    }

    pub fn witness_count(&self) -> usize {
        self.keys.values().map(Vec::len).sum()
    }
}

impl Rows {
    /// Unestablished signature promises on the surviving assignments.
    /// Grouping and projection hide columns, never their obligations.
    pub fn unproven(&self) -> BTreeSet<&Obligation> {
        let mut out = BTreeSet::new();
        self.visit_bodies(|step| {
            if let Step::Body { unproven, .. } = step {
                out.extend(unproven);
            }
        });
        out
    }

    /// Visit the supporting body steps once, including witnesses under a
    /// grouping. Keeps a check alongside the atoms that produced its value.
    pub fn visit_bodies<'a>(&'a self, mut visit: impl FnMut(&'a Step)) {
        let mut seen = std::collections::HashSet::new();
        let mut todo: Vec<_> = self.keys.values().rev().collect();
        while let Some(proofs) = todo.pop() {
            for step in proofs.iter().flatten() {
                if !seen.insert(Rc::as_ptr(step)) {
                    continue;
                }
                match step.as_ref() {
                    Step::Body { .. } => visit(step.as_ref()),
                    Step::Group { groups, .. } => todo.extend(groups.values()),
                    Step::Absent { .. } => (),
                }
            }
        }
    }

    /// For already materialized finite key sets, difference compares the
    /// observed keys. Pattern anti-joins use a separate snapshot contract.
    pub fn combine(&self, op: Operator, other: &Rows) -> Result<Self, String> {
        self.combine_with(op, other, "rows", None)
    }
}

/// One term per column. An open column matches every value.
pub type Selection = [Option<Ground>];

fn matches(key: &Key, selection: &Selection) -> bool {
    key.iter()
        .zip(selection)
        .all(|(term, want)| want.as_ref().is_none_or(|w| w == term))
}

impl<S: Clone> Rows<S> {
    /// Every row that agrees with the chosen columns, in key order.
    pub fn matching<'a>(
        &'a self,
        selection: &'a Selection,
    ) -> impl Iterator<Item = (&'a Key, &'a Vec<Proof<S>>)> {
        self.keys
            .iter()
            .filter(move |(key, _)| matches(key, selection))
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
        for (key, proofs) in &self.keys {
            out.keys
                .entry(select(key, slots))
                .or_default()
                .extend(proofs.iter().cloned());
        }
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
        let mut groups = BTreeMap::<Key, Groups<S>>::new();
        for (key, proofs) in &self.keys {
            groups
                .entry(select(key, by))
                .or_default()
                .entry(key[distinct].clone())
                .or_default()
                .extend(proofs.iter().cloned());
        }
        for (key, groups) in groups {
            if groups.len() >= required {
                out.keys.insert(
                    key,
                    vec![vec![Rc::new(S::group(column.clone(), required, groups))]],
                );
            } else {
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
        if op == Operator::Union {
            for ps in self.keys.values().chain(other.keys.values()) {
                charge(&mut remaining, steps(ps))?;
            }
            out.keys = self.keys.clone();
            out.rejected = self.rejected.clone();
            let order = indices(&other.columns, &self.columns)?;
            for (key, proofs) in &other.keys {
                out.keys
                    .entry(select(key, &order))
                    .or_default()
                    .extend(proofs.iter().cloned());
            }
            for (key, reason) in &other.rejected {
                out.reject(select(key, &order), reason.clone());
            }
            out.rejected.retain(|key, _| !out.keys.contains_key(key));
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
        let mut index = HashMap::<Key, Vec<_>>::new();
        for (key, proofs) in &other.keys {
            index
                .entry(select(key, &right))
                .or_default()
                .push((key, proofs));
        }

        let mut open = HashMap::<Key, Vec<_>>::new();
        for (key, reason) in &other.rejected {
            if reason.incomplete() {
                open.entry(select(key, &right))
                    .or_default()
                    .push((key, reason));
            }
        }
        if op == Operator::Minus {
            let missing: Vec<_> = complete
                .map(|closed| other.predicates.difference(closed).cloned().collect())
                .unwrap_or_default();
            let absent = complete.map(|_| {
                Rc::new(S::absent(
                    label.into(),
                    other.predicates.iter().cloned().collect(),
                ))
            });
            // A positive conflict is decisive even if an earlier exclusion
            // was undecidable. Never publish a key on the basis of a gap.
            let candidates = self.keys.keys().chain(self.rejected.keys());
            for key in candidates {
                let previous = self.rejected.get(key);
                let common = select(key, &left);
                let reason = if let Some(known) = previous.filter(|r| !r.incomplete()) {
                    known.clone()
                } else if let Some(conflicts) = index.get(&common) {
                    for (_, ps) in conflicts {
                        charge(&mut remaining, steps(ps))?;
                    }
                    let witnesses = conflicts
                        .iter()
                        .flat_map(|(_, ps)| ps.iter().cloned())
                        .collect();
                    Reason::Excluded {
                        pattern: label.into(),
                        witnesses,
                    }
                } else if let Some(unresolved) = previous {
                    unresolved.clone()
                } else if !missing.is_empty() {
                    Reason::Incomplete {
                        pattern: label.into(),
                        missing: missing.clone(),
                    }
                } else if let Some(unknown) = open.get(&common) {
                    unknown[0].1.clone()
                } else {
                    charge(&mut remaining, steps(&self.keys[key]))?;
                    if absent.is_some() {
                        charge(&mut remaining, self.keys[key].len())?;
                    }
                    let mut evidence = self.keys[key].clone();
                    if let Some(step) = &absent {
                        for proof in &mut evidence {
                            proof.push(step.clone());
                        }
                    }
                    out.keys.insert(key.clone(), evidence);
                    continue;
                };
                out.reject(key.clone(), reason);
            }
            return Ok(out);
        }

        let extend = |key: &Key, partner: &Key| {
            let mut joined = key.clone();
            joined.extend(select(partner, &extra));
            joined
        };
        // Join the lower bounds for definite membership. Join every
        // compatible unresolved alternative for the remaining possibilities.
        for key in self.keys.keys().chain(self.rejected.keys()) {
            let common = select(key, &left);
            let matches = index.get(&common);
            let possible = open.get(&common);
            if let Some(reason) = self.rejected.get(key) {
                if let Some(partners) = matches {
                    for (partner, _) in partners {
                        out.reject(extend(key, partner), reason.clone());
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
                continue;
            }
            if let Some(partners) = possible {
                for (partner, reason) in partners {
                    out.reject(extend(key, partner), (*reason).clone());
                }
            }
            if let Some(partners) = matches {
                for (partner, right_proofs) in partners {
                    let left_proofs = &self.keys[key];
                    charge(
                        &mut remaining,
                        steps(left_proofs).saturating_mul(right_proofs.len()),
                    )?;
                    charge(
                        &mut remaining,
                        steps(right_proofs).saturating_mul(left_proofs.len()),
                    )?;
                    let evidence = out.keys.entry(extend(key, partner)).or_default();
                    for l in left_proofs {
                        for r in right_proofs.iter() {
                            evidence.push(l.iter().chain(r).cloned().collect());
                        }
                    }
                }
            } else if extra.is_empty() && possible.is_none() {
                out.reject(key.clone(), other.reason(&common).unwrap().clone());
            }
        }
        // When the right input is the candidate pool, keep left-hand
        // failures (including the implicit zero-count of an unseen group).
        if left.len() == self.columns.len() {
            let order = indices(&other.columns, &self.columns)?;
            let all = indices(&other.columns, &out.columns)?;
            for partner in other.keys.keys() {
                let k = select(partner, &order);
                if let Some(reason) = self.reason(&k) {
                    out.reject(select(partner, &all), reason.clone());
                }
            }
        }
        out.rejected.retain(|key, _| !out.keys.contains_key(key));
        Ok(out)
    }
}
