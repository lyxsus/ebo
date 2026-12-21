//! Retain only input coordinates across revisions. Materialization resolves
//! those coordinates in the *current* view, including nested rejection proofs.
use super::{Key, MAX_PROOF_STEPS, PROOF_LIMIT, Result, Rows, Step, err, positive::Positive};
use crate::algebra::{Evidence, Groups, Proof, Reason};
use rdfx_core::Iri;
use std::{collections::HashMap, rc::Rc};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Recipe {
    Body {
        input: usize,
        body: usize,
        values: Rc<Key>,
    },
    Group {
        column: String,
        required: usize,
        groups: Groups<Self>,
    },
    Absent {
        pattern: String,
        complete: Vec<Iri>,
    },
}

impl Evidence for Recipe {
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

/// A shared group can appear in many product rows. Account for the work
/// needed to expand it in an explanation, even if its storage is shared.
pub(super) fn charge(rows: &Rows<Recipe>, used: &mut usize) -> Result<()> {
    fn add(used: &mut usize, n: usize) -> Result<()> {
        *used = used.saturating_add(n);
        if *used > MAX_PROOF_STEPS {
            return Err(err(PROOF_LIMIT));
        }
        Ok(())
    }
    fn proofs(used: &mut usize, ps: &[Proof<Recipe>]) -> Result<()> {
        for p in ps {
            add(used, p.len())?;
            for step in p {
                if let Recipe::Group { groups, .. } = step.as_ref() {
                    for nested in groups.values() {
                        proofs(used, nested)?;
                    }
                }
            }
        }
        Ok(())
    }
    for ps in rows.keys.values() {
        proofs(used, ps)?;
    }
    for reason in rows.rejected.values() {
        add(used, 1)?;
        match reason {
            Reason::Excluded { witnesses, .. } => proofs(used, witnesses)?,
            Reason::Count { groups, .. } => {
                for p in groups.values() {
                    proofs(used, p)?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}

// Only changes to a retained proof can invalidate its evidence. In particular,
// touching an unrelated right-hand candidate is not a change to an absence.
pub(super) fn touched(proofs: &[Proof<Recipe>], inputs: &[Positive]) -> bool {
    proofs.iter().flatten().any(|step| match step.as_ref() {
        Recipe::Body { input, values, .. } => {
            let source = &inputs[*input];
            source
                .changes
                .evidence
                .contains(&values[..source.plan.columns.len()])
        }
        Recipe::Group { groups, .. } => groups.values().any(|p| touched(p, inputs)),
        Recipe::Absent { .. } => false,
    })
}
pub(super) fn reason_touched(r: &Reason<Recipe>, inputs: &[Positive]) -> bool {
    match r {
        Reason::Excluded { witnesses, .. } => touched(witnesses, inputs),
        Reason::Count { groups, .. } => groups.values().any(|p| touched(p, inputs)),
        _ => false,
    }
}

/// Products share their inputs. Resolve a shared input only once within
/// this immutable partition. All recipe pointers stay alive until the
/// materialization ends and are used solely as map keys.
struct Resolver<'a> {
    inputs: &'a [Positive],
    steps: HashMap<*const Recipe, Rc<Step>>,
}

impl<'a> Resolver<'a> {
    fn step(&mut self, recipe: &'a Rc<Recipe>) -> Rc<Step> {
        let id = Rc::as_ptr(recipe);
        if let Some(existing) = self.steps.get(&id) {
            return existing.clone();
        }
        let step = match recipe.as_ref() {
            Recipe::Body {
                input,
                body,
                values,
            } => self.inputs[*input].body(*body, values),
            Recipe::Group {
                column,
                required,
                groups,
            } => Rc::new(Step::Group {
                column: column.clone(),
                required: *required,
                groups: self.groups(groups),
            }),
            Recipe::Absent { pattern, complete } => Rc::new(Step::Absent {
                pattern: pattern.clone(),
                complete: complete.clone(),
            }),
        };
        if Rc::strong_count(recipe) > 1 {
            self.steps.insert(id, step.clone());
        }
        step
    }

    fn proofs(&mut self, proofs: &'a [Proof<Recipe>]) -> Vec<Proof> {
        proofs
            .iter()
            .map(|p| p.iter().map(|s| self.step(s)).collect())
            .collect()
    }
    fn groups(&mut self, groups: &'a Groups<Recipe>) -> Groups {
        groups
            .iter()
            .map(|(v, p)| (v.clone(), self.proofs(p)))
            .collect()
    }
    fn reason(&mut self, reason: &'a Reason<Recipe>) -> Reason {
        match reason {
            Reason::Count {
                column,
                required,
                groups,
            } => Reason::Count {
                column: column.clone(),
                required: *required,
                groups: self.groups(groups),
            },
            Reason::Excluded { pattern, witnesses } => Reason::Excluded {
                pattern: pattern.clone(),
                witnesses: self.proofs(witnesses),
            },
            Reason::Incomplete { pattern, missing } => Reason::Incomplete {
                pattern: pattern.clone(),
                missing: missing.clone(),
            },
            Reason::Missing => Reason::Missing,
        }
    }
}

pub(super) fn extend(out: &mut Rows, rows: &Rows<Recipe>, inputs: &[Positive], key: Option<&Key>) {
    let mut resolver = Resolver {
        inputs,
        steps: HashMap::new(),
    };
    if let Some(key) = key {
        if let Some(p) = rows.keys.get(key) {
            out.keys.insert(key.clone(), resolver.proofs(p));
        } else if let Some(r) = rows.rejected.get(key) {
            out.rejected.insert(key.clone(), resolver.reason(r));
        }
    } else {
        out.keys.extend(
            rows.keys
                .iter()
                .map(|(k, p)| (k.clone(), resolver.proofs(p))),
        );
        out.rejected.extend(
            rows.rejected
                .iter()
                .map(|(k, r)| (k.clone(), resolver.reason(r))),
        );
    }
}

pub(super) fn empty(rows: &Rows<Recipe>, inputs: &[Positive]) -> Rows {
    let mut out = Rows::new(rows.columns.clone());
    out.predicates = rows.predicates.clone();
    out.fallback = Resolver {
        inputs,
        steps: HashMap::new(),
    }
    .reason(&rows.fallback);
    out
}
