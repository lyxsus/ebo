//! Give each occurrence of a pattern a fresh set of private slots.
//! Joining shares only named public columns. Projection hides, never erases.
use super::*;
use crate::algebra::{Operation, Operator};
use rdfx_core::{Iri, Port};
use std::ops::Range;

pub(crate) struct Atom {
    pub subject: Port,
    pub predicate: Iri,
    pub object: Port,
}
impl Atom {
    pub fn ground(&self, assignment: &[Ground]) -> Row {
        let term = |p: &Port| match p {
            Port::Constant(g) => g.clone(),
            Port::Slot(s) => assignment[*s].clone(),
        };
        [
            term(&self.subject),
            Ground::Iri(self.predicate.clone()),
            term(&self.object),
        ]
    }
}

pub(crate) struct Body {
    pub site: String,
    pub atoms: Range<usize>,
    pub slots: BTreeMap<String, usize>,
}

#[derive(Default)]
pub(crate) struct Query {
    pub slots: usize,
    pub atoms: Vec<Atom>,
    pub bodies: Vec<Body>,
    pub group: Vec<usize>,
}

impl Query {
    pub fn compile(plan: &Plan, group: &[String]) -> Result<Self> {
        let mut out = Self::default();
        for col in group {
            let i = plan
                .columns
                .iter()
                .position(|n| n == col)
                .ok_or_else(|| err(format!("unknown group column {col}")))?;
            if out.group.contains(&i) {
                return Err(err("duplicate group column"));
            }
            out.group.push(i);
        }
        out.append(plan, &BTreeMap::new(), 0)?;
        Ok(out)
    }
    fn fresh(&mut self) -> usize {
        let s = self.slots;
        self.slots += 1;
        s
    }
    fn append(
        &mut self,
        plan: &Plan,
        visible: &BTreeMap<String, usize>,
        depth: usize,
    ) -> Result<()> {
        if depth >= 96 || self.bodies.len() >= 4096 {
            return Err(err("watch plan exceeds the composition budget"));
        }
        let mut scope = BTreeMap::new();
        for name in &plan.columns {
            let slot = visible.get(name).copied().unwrap_or_else(|| self.fresh());
            scope.insert(name.clone(), slot);
        }
        match plan.op.as_ref() {
            Operation::Project(input, _) => self.append(input, &scope, depth + 1)?,
            Operation::Combine(Operator::Join, a, b) => {
                self.append(a, &scope, depth + 1)?;
                self.append(b, &scope, depth + 1)?;
            }
            Operation::Leaf {
                pattern,
                site,
                contracts,
            } if contracts.is_empty() => {
                let vars: Vec<_> = pattern
                    .variables()
                    .iter()
                    .map(|name| *scope.entry(name.clone()).or_insert_with(|| self.fresh()))
                    .collect();
                let port = |p: &Port| match p {
                    Port::Slot(slot) => Port::Slot(vars[*slot]),
                    c => c.clone(),
                };
                let start = self.atoms.len();
                for t in pattern.atoms() {
                    self.atoms.push(Atom {
                        subject: port(&t.subject.value),
                        predicate: t.predicate.value.clone(),
                        object: port(&t.object.value),
                    });
                }
                self.bodies.push(Body {
                    site: site.clone(),
                    atoms: start..self.atoms.len(),
                    slots: scope,
                });
            }
            _ => {
                return Err(err(
                    "watch accepts positive joins and projections of patterns without signature hints",
                ));
            }
        }
        if self.atoms.len() > 32768 || self.slots > 32768 {
            return Err(err("watch exceeds 32768 atoms or slots"));
        }
        Ok(())
    }
}
