//! Retain only input coordinates across revisions. Materialization resolves
//! those coordinates in the *current* view, including nested rejection proofs.
use super::{Key, MAX_PROOF_STEPS, PROOF_LIMIT, Result, Rows, Step, err, policy::Inputs};
use crate::algebra::{Evidence, Groups, Proof, Reason, listed};
use ebo_core::Iri;
use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Recipe {
    Body {
        input: usize,
        body: usize,
        values: Rc<Key>,
    },
    Indexed {
        input: usize,
        group: Key,
        distinct: usize,
        required: usize,
        version: u64,
        steps: usize,
    },
    Group {
        column: String,
        required: usize,
        groups: Groups<Rc<Self>>,
    },
    Absent {
        pattern: String,
        complete: Vec<Iri>,
    },
}

impl Evidence for Rc<Recipe> {
    fn group(column: String, required: usize, groups: Groups<Self>) -> Self {
        Rc::new(Recipe::Group {
            column,
            required,
            groups,
        })
    }
    fn absent(pattern: String, complete: Vec<Iri>) -> Self {
        Rc::new(Recipe::Absent { pattern, complete })
    }
}

pub(super) fn charge_steps(used: &mut usize, n: usize) -> Result<()> {
    *used = used.saturating_add(n);
    if *used > MAX_PROOF_STEPS {
        return Err(err(PROOF_LIMIT));
    }
    Ok(())
}

/// A shared group can appear in many product rows. Account for the work
/// needed to expand it in an explanation, even if its storage is shared.
pub(super) fn charge(rows: &Rows<Rc<Recipe>>, used: &mut usize) -> Result<()> {
    fn proof(used: &mut usize, steps: &[Rc<Recipe>]) -> Result<()> {
        charge_steps(used, steps.len())?;
        for step in steps {
            match step.as_ref() {
                Recipe::Indexed { steps, .. } => charge_steps(used, *steps)?,
                Recipe::Group { groups, .. } => {
                    for nested in groups.values().flatten() {
                        proof(used, nested)?;
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }
    proof(used, rows.keys.steps())?;
    for reason in rows.rejected.values() {
        charge_steps(used, 1)?;
        match reason {
            Reason::Excluded { witnesses, .. } => {
                for p in witnesses {
                    proof(used, p)?;
                }
            }
            Reason::Count { groups, .. } => {
                for p in groups.values().flatten() {
                    proof(used, p)?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}

// Only changes to a retained proof can invalidate its evidence. In particular,
// touching an unrelated right-hand candidate is not a change to an absence.
pub(super) fn touched(steps: &[Rc<Recipe>], inputs: &Inputs) -> bool {
    steps.iter().any(|step| match step.as_ref() {
        Recipe::Body { input, values, .. } => {
            let source = &inputs.sources[*input];
            source
                .changes
                .evidence
                .contains(&values[..source.plan.columns.len()])
        }
        Recipe::Indexed { input, group, .. } => inputs.origins_changed(*input, group),
        Recipe::Group { groups, .. } => groups.values().flatten().any(|p| touched(p, inputs)),
        Recipe::Absent { .. } => false,
    })
}
pub(super) fn reason_touched(r: &Reason<Rc<Recipe>>, inputs: &Inputs) -> bool {
    match r {
        Reason::Excluded { witnesses, .. } => witnesses.iter().any(|p| touched(p, inputs)),
        Reason::Count { groups, .. } => groups.values().flatten().any(|p| touched(p, inputs)),
        _ => false,
    }
}

/// Products share their inputs. Resolve a shared input only once within
/// this immutable partition. All recipe pointers stay alive until the
/// materialization ends and are used solely as map keys.
struct Resolver<'a> {
    inputs: &'a Inputs,
    steps: HashMap<*const Recipe, Step>,
}

impl<'a> Resolver<'a> {
    fn step(&mut self, recipe: &'a Rc<Recipe>) -> Step {
        let id = Rc::as_ptr(recipe);
        if let Some(existing) = self.steps.get(&id) {
            return existing.clone();
        }
        let step = match recipe.as_ref() {
            Recipe::Body {
                input,
                body,
                values,
            } => self.inputs.sources[*input].body(*body, values),
            Recipe::Indexed {
                input,
                group,
                distinct,
                required,
                ..
            } => Step::group(
                self.inputs.sources[*input].plan.columns[*distinct].clone(),
                *required,
                self.inputs.group_proofs(*input, group, *distinct),
            ),
            Recipe::Group {
                column,
                required,
                groups,
            } => Step::group(column.clone(), *required, self.groups(groups)),
            Recipe::Absent { pattern, complete } => Step::absent(pattern.clone(), complete.clone()),
        };
        if Rc::strong_count(recipe) > 1 {
            self.steps.insert(id, step.clone());
        }
        step
    }

    fn proofs(&mut self, proofs: impl Iterator<Item = &'a [Rc<Recipe>]>) -> Vec<Proof> {
        proofs
            .map(|p| p.iter().map(|s| self.step(s)).collect())
            .collect()
    }
    fn groups(&mut self, groups: &'a Groups<Rc<Recipe>>) -> Groups {
        groups
            .iter()
            .map(|(v, p)| (v.clone(), self.proofs(listed(p))))
            .collect()
    }
    fn reason(&mut self, reason: &'a Reason<Rc<Recipe>>) -> Reason {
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
                witnesses: self.proofs(listed(witnesses)),
            },
            Reason::Incomplete { pattern, missing } => Reason::Incomplete {
                pattern: pattern.clone(),
                missing: missing.clone(),
            },
            Reason::Missing => Reason::Missing,
        }
    }
}

pub(super) fn extend(
    out: &mut Rows,
    keys: &mut BTreeMap<Key, Vec<Proof>>,
    rows: &Rows<Rc<Recipe>>,
    inputs: &Inputs,
    key: Option<&Key>,
) {
    let mut resolver = Resolver {
        inputs,
        steps: HashMap::new(),
    };
    if let Some(key) = key {
        if let Some(p) = rows.keys.get(key) {
            keys.insert(key.clone(), resolver.proofs(p.iter()));
        } else if let Some(r) = rows.rejected.get(key) {
            out.rejected.insert(key.clone(), resolver.reason(r));
        }
    } else {
        keys.extend(
            rows.keys
                .iter()
                .map(|(k, p)| (k.to_vec(), resolver.proofs(p.iter()))),
        );
        out.rejected.extend(
            rows.rejected
                .iter()
                .map(|(k, r)| (k.clone(), resolver.reason(r))),
        );
    }
}

pub(super) fn empty(rows: &Rows<Rc<Recipe>>, inputs: &Inputs) -> Rows {
    let mut out = Rows::new(rows.columns.clone());
    out.predicates = rows.predicates.clone();
    out.fallback = Resolver {
        inputs,
        steps: HashMap::new(),
    }
    .reason(&rows.fallback);
    out
}
