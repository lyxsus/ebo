//! Host-bound proof exchange for positive M1 requests. No certificate field
//! can choose the graph path, policy, rule definitions or requested row.
use crate::{
    Observation,
    graph::Graph,
    obligation::{Case, Kind},
};
use ebo_core::{Port, Profile, Request};
use ebo_kernel::{Atom, MAX_STEPS, MAX_WIDTH, Rule, Step, Term, Theory};
use ebo_modules::content_id;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const FORMAT: &str = "ebo-proof/1";
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Instruction {
    Assume(u32),
    Apply { rule: u32, inputs: Vec<u32> },
}
impl From<&Instruction> for Step {
    fn from(op: &Instruction) -> Self {
        match op {
            Instruction::Assume(n) => Self::Assume(*n),
            Instruction::Apply { rule, inputs } => Self::Apply {
                rule: *rule,
                inputs: inputs.clone(),
            },
        }
    }
}
impl From<&Step> for Instruction {
    fn from(op: &Step) -> Self {
        match op {
            Step::Assume(n) => Self::Assume(*n),
            Step::Apply { rule, inputs } => Self::Apply {
                rule: *rule,
                inputs: inputs.clone(),
            },
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Certificate {
    format: String,
    source: String,
    graph: String,
    proofs: Vec<Vec<Instruction>>,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub selected: Vec<String>,
    pub variables: Vec<String>,
    pub bindings: Vec<Vec<String>>,
    pub steps: usize,
}

/// Prepared only from host-supplied source. Any load is still the caller's job.
pub struct Question {
    request: Request,
    digest: String,
}

fn id(i: impl TryInto<u32>) -> Result<u32, String> {
    i.try_into()
        .map_err(|_| "proof identifier out of range".into())
}
fn slot(i: usize) -> Result<Term, String> {
    if i >= MAX_WIDTH {
        return Err("pattern exceeds proof slot limit".into());
    }
    Ok(Term::Slot(i as u16))
}

fn triple(s: Term, p: Term, o: Term) -> Atom {
    Atom {
        relation: 0,
        terms: vec![s, p, o],
    }
}
fn joined(terms: Vec<Term>) -> Atom {
    Atom { relation: 1, terms }
}
fn answer(terms: Vec<Term>) -> Atom {
    Atom { relation: 2, terms }
}

impl Question {
    pub fn parse(source: &str) -> Result<Self, String> {
        let request = ebo_core::prepare(&ebo_syntax::parse(source, ebo_syntax::Entry::Program))
            .map_err(|d| format!("{} {}", d.code, d.message))?;
        if request.pattern().variables().len() > MAX_WIDTH
            || request.pattern().atoms().len() > MAX_WIDTH
        {
            return Err("pattern exceeds proof width".into());
        }
        Ok(Self {
            request,
            digest: content_id(source.as_bytes()),
        })
    }

    pub fn resource(&self) -> &str {
        &self.request.snapshot().resource.value
    }

    /// Translate untrusted paths into proof programs. Check before emitting.
    pub fn issue(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let observed = Observation::from_turtle(&self.request, bytes).map_err(|d| d.message)?;
        let mut proofs = vec![];
        let mut total = 0;
        for witness in observed.explain(self.request.selected()) {
            let mut proof = vec![];
            let mut inputs = vec![];
            for path in witness.paths {
                let (first, rest) = path.split_first().ok_or("missing support")?;
                let mut root = id(proof.len())?;
                proof.push(Instruction::Assume(id(*first)?));
                for edge in rest {
                    let next = id(proof.len())?;
                    proof.push(Instruction::Assume(id(*edge)?));
                    proof.push(Instruction::Apply {
                        rule: 2,
                        inputs: vec![root, next],
                    });
                    root = id(proof.len() - 1)?;
                }
                inputs.push(root);
            }
            let join = id(proof.len())?;
            proof.push(Instruction::Apply { rule: 0, inputs });
            proof.push(Instruction::Apply {
                rule: 1,
                inputs: vec![join],
            });
            total += proof.len();
            if total > MAX_STEPS {
                return Err("proof step budget exceeded".into());
            }
            proofs.push(proof);
        }
        if proofs.is_empty() {
            return Err("no positive witness for the selected row".into());
        }
        let encoded = serde_json::to_vec(&Certificate {
            format: FORMAT.into(),
            source: self.digest.clone(),
            graph: content_id(bytes),
            proofs,
        })
        .map_err(|e| e.to_string())?;
        self.verify(bytes, &encoded)?;
        Ok(encoded)
    }

    /// Verification reads raw assertions and the request. It never invokes
    /// subclass closure, query planning, witness search or the old verifier.
    pub fn verify(&self, bytes: &[u8], wire: &[u8]) -> Result<Receipt, String> {
        self.replay(bytes, wire, None)
    }

    /// Verify a certificate and add each question the kernel answered to
    /// `cases`, for the Lean model. It keeps those before a rejection.
    pub fn export(&self, bytes: &[u8], wire: &[u8], cases: &mut String) -> Result<Receipt, String> {
        self.replay(bytes, wire, Some(cases))
    }

    fn replay(
        &self,
        bytes: &[u8],
        wire: &[u8],
        mut cases: Option<&mut String>,
    ) -> Result<Receipt, String> {
        if wire.len() > MAX_BYTES {
            return Err("proof exceeds byte limit".into());
        }
        let cert: Certificate =
            serde_json::from_slice(wire).map_err(|e| format!("invalid proof: {e}"))?;
        if cert.format != FORMAT || cert.source != self.digest || cert.graph != content_id(bytes) {
            return Err("proof format, request or graph revision mismatch".into());
        }
        let steps = cert.proofs.iter().map(Vec::len).sum::<usize>();
        if cert.proofs.is_empty() || steps > MAX_STEPS {
            return Err("missing evidence or proof budget exceeded".into());
        }
        let mut graph = Graph::read(bytes)?;
        let facts: Vec<_> = graph
            .occurrences
            .iter()
            .map(|&[s, p, o]| {
                Ok(triple(
                    Term::Constant(id(s)?),
                    Term::Constant(id(p)?),
                    Term::Constant(id(o)?),
                ))
            })
            .collect::<Result<_, String>>()?;
        let pattern = self.request.pattern();
        let mut port = |p: &Port| match p {
            Port::Slot(v) => slot(*v),
            Port::Constant(c) => Ok(Term::Constant(id(graph.term(c.clone()))?)),
        };
        let mut body = vec![];
        for a in pattern.atoms() {
            let s = port(&a.subject.value)?;
            let o = port(&a.object.value)?;
            body.push((s, a.predicate.value.clone(), o));
        }
        let body = body
            .into_iter()
            .map(|(s, p, o)| {
                Ok(triple(
                    s,
                    Term::Constant(id(graph.term(crate::Ground::Iri(p)))?),
                    o,
                ))
            })
            .collect::<Result<_, String>>()?;
        let all = joined(
            (0..pattern.variables().len())
                .map(slot)
                .collect::<Result<_, _>>()?,
        );
        let public = answer(
            pattern
                .columns()
                .iter()
                .map(|c| slot(c.slot.value))
                .collect::<Result<_, _>>()?,
        );
        let mut rules = vec![
            Rule {
                body,
                head: all.clone(),
            },
            Rule {
                body: vec![all],
                head: public,
            },
        ];
        if self.request.snapshot().profile.value == Profile::Subclass {
            let ty = Term::Constant(id(graph.rdf_type)?);
            let sub = Term::Constant(id(graph.subclass)?);
            let [x, a, b] = [0, 1, 2].map(Term::Slot);
            rules.push(Rule {
                body: vec![triple(x, ty, a), triple(a, sub, b)],
                head: triple(x, ty, b),
            });
        }
        let goal = answer(
            self.request
                .selected()
                .iter()
                .map(|i| {
                    Ok(Term::Constant(id(
                        graph.term(crate::Ground::Iri(i.clone()))
                    )?))
                })
                .collect::<Result<_, String>>()?,
        );
        let theory = Theory::new(&rules).map_err(|e| e.to_string())?;
        let mut bindings = BTreeSet::new();
        for proof in cert.proofs {
            let program = proof.iter().map(Step::from).collect::<Vec<_>>();
            let answer = theory.check(&facts, &goal, &program);
            if let Some(cases) = cases.as_deref_mut() {
                Case {
                    kind: Kind::Check,
                    name: "certificate",
                    rules: &rules,
                    facts: &facts,
                    goal: &goal,
                    steps: &program,
                }
                .write(cases, &answer);
            }
            let trace = answer.map_err(|e| e.to_string())?;
            let row = trace
                .iter()
                .find(|a| a.relation == 1)
                .ok_or("missing join")?;
            let values = row
                .terms
                .iter()
                .map(|term| match term {
                    Term::Constant(i) => Ok(graph.terms.name(*i).as_str().to_string()),
                    _ => Err("non-ground binding"),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if !bindings.insert(values) {
                return Err("duplicate witness binding".into());
            }
        }
        Ok(Receipt {
            selected: self
                .request
                .selected()
                .iter()
                .map(|n| n.as_str().to_string())
                .collect(),
            variables: pattern.variables().to_vec(),
            bindings: bindings.into_iter().collect(),
            steps,
        })
    }
}
