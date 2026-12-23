//! Proof exchange for linked programs. A host evaluates the program once more
//! with symbolic snapshots, which yields the exact question without running a
//! rule or a query. A certificate then answers it in kernel steps.
mod lower;
mod path;
mod scan;
mod transcribe;

use super::{Policy, Result, Row};
use crate::{
    Ground,
    algebra::{Key, Operator, Plan, indices, select},
    obligation::{Case, Kind},
    program::Value,
    proof::MAX_BYTES,
    reason::Regime,
    view::Data,
};
use ebo_core::Iri;
use ebo_kernel::{Atom, MAX_STEPS, Step, Term, Theory};
use lower::{Lowered, Root};
use oxrdf::GraphName;
pub(crate) use path::{Path, Start};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

pub const FORMAT: &str = "ebo-proof/2";
/// Operations that a certificate can replay, for messages.
pub(crate) const OPERATIONS: &str = "graph |, snapshot, add, remove, asserted, derive, conclusions, match with a pattern, project, rows & | -, paths, why and evidenceFor";

thread_local! {
    /// Set when a symbolic evaluation depended on whether two values are equal.
    pub(crate) static UNDECIDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) enum Graph {
    Raw(Rc<Data>, GraphName),
    Concluded(Rc<Run>),
    Union(Rc<Graph>, Rc<Graph>),
}

pub(crate) struct Snapshot {
    graph: Rc<Graph>,
    profile: Regime,
    /// Predicates whose absence counts. None closes every predicate.
    complete: Option<BTreeSet<Iri>>,
    /// The program selected a schema for paths in this snapshot.
    shaped: bool,
}

pub(crate) struct Run {
    view: Rc<Snapshot>,
    policy: Rc<Policy>,
}

pub(crate) struct Answer {
    columns: Vec<String>,
    op: Rows,
}

enum Rows {
    Match(Rc<Snapshot>, Plan),
    Project(Rc<Answer>, Vec<usize>),
    Combine(Operator, Rc<Answer>, Rc<Answer>),
}

/// A symbolic value. Only operations with a kernel translation accept one, so
/// a program that needs anything else fails instead of trusting a result.
#[derive(Clone)]
pub struct Question(Part);

#[derive(Clone)]
enum Part {
    Graph(Rc<Graph>),
    Snapshot(Rc<Snapshot>),
    Run(Rc<Run>),
    Rows(Rc<Answer>),
    Path(Rc<Path>),
    Reached(Rc<Path>),
    Why(Rc<Answer>, Key),
    Evidence(Rc<Run>, Row),
}

fn unsupported<T>() -> Result<T> {
    Err("this operation has no proof replay".into())
}

impl Question {
    /// Use the names of the ordinary values, so type annotations still hold.
    pub(crate) fn kind(&self) -> &'static str {
        match self.0 {
            Part::Graph(_) => "graph",
            Part::Snapshot(_) => "snapshot",
            Part::Run(_) => "derivation",
            Part::Rows(_) => "rows",
            Part::Path(_) => "path",
            Part::Why(..) | Part::Reached(_) => "explanation",
            Part::Evidence(..) => "evidence",
        }
    }

    /// The same evaluated value, as opposed to one with equal contents.
    pub(crate) fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Part::Graph(a), Part::Graph(b)) => Rc::ptr_eq(a, b),
            (Part::Snapshot(a), Part::Snapshot(b)) => Rc::ptr_eq(a, b),
            (Part::Run(a), Part::Run(b)) => Rc::ptr_eq(a, b),
            (Part::Rows(a), Part::Rows(b)) => Rc::ptr_eq(a, b),
            (Part::Path(a), Part::Path(b)) | (Part::Reached(a), Part::Reached(b)) => {
                Rc::ptr_eq(a, b)
            }
            (Part::Why(a, x), Part::Why(b, y)) => Rc::ptr_eq(a, b) && x == y,
            (Part::Evidence(a, x), Part::Evidence(b, y)) => Rc::ptr_eq(a, b) && x == y,
            _ => false,
        }
    }

    pub(crate) fn raw(data: Rc<Data>) -> Self {
        Self(Part::Graph(Rc::new(Graph::Raw(
            data,
            GraphName::DefaultGraph,
        ))))
    }

    pub(crate) fn snapshot(
        &self,
        profile: Regime,
        name: GraphName,
        complete: Option<BTreeSet<Iri>>,
        shaped: bool,
    ) -> Result<Self> {
        let Part::Graph(graph) = &self.0 else {
            return unsupported();
        };
        let graph = if name.is_default_graph() {
            graph.clone()
        } else {
            match graph.as_ref() {
                Graph::Raw(data, _) if data.dataset.graph(&name).is_some() => {
                    Rc::new(Graph::Raw(data.clone(), name))
                }
                _ => return Err(format!("missing graph {name}")),
            }
        };
        Ok(Self(Part::Snapshot(Rc::new(Snapshot {
            graph,
            profile,
            complete,
            shaped,
        }))))
    }

    /// Read a graph the way a query does when no snapshot was made.
    pub(crate) fn viewed(self) -> Result<Self> {
        match self.0 {
            Part::Graph(_) => self.snapshot(
                Regime::None,
                GraphName::DefaultGraph,
                Some(BTreeSet::new()),
                false,
            ),
            Part::Snapshot(_) => Ok(self),
            _ => Err(format!("expected a graph or snapshot, got {}", self.kind())),
        }
    }

    pub(crate) fn asserted(&self) -> Result<Self> {
        match &self.0 {
            Part::Snapshot(view) => Ok(Self(Part::Graph(view.graph.clone()))),
            _ => unsupported(),
        }
    }

    /// An edit of plain source data gives plain source data.
    pub(crate) fn revise(&self, delta: &Data, add: bool) -> Result<Self> {
        let Part::Snapshot(view) = &self.0 else {
            return unsupported();
        };
        let Graph::Raw(data, name) = view.graph.as_ref() else {
            return Err("proof replay supports edits of source data only".into());
        };
        let data = if add {
            data.add(name, delta)
        } else {
            data.remove(name, delta)
        }?;
        Ok(Self(Part::Snapshot(Rc::new(Snapshot {
            graph: Rc::new(Graph::Raw(Rc::new(data), name.clone())),
            profile: view.profile,
            complete: view.complete.clone(),
            shaped: view.shaped,
        }))))
    }

    pub(crate) fn derive(&self, policy: Rc<Policy>) -> Result<Self> {
        match &self.0 {
            Part::Snapshot(view) if view.profile == Regime::None => {
                Ok(Self(Part::Run(Rc::new(Run {
                    view: view.clone(),
                    policy,
                }))))
            }
            Part::Snapshot(_) => Err("rules require a raw snapshot with inference off".into()),
            _ => unsupported(),
        }
    }

    pub(crate) fn conclusions(&self) -> Result<Self> {
        match &self.0 {
            Part::Run(run) => Ok(Self(Part::Graph(Rc::new(Graph::Concluded(run.clone()))))),
            _ => unsupported(),
        }
    }

    pub(crate) fn evidence(&self, goal: Row) -> Result<Self> {
        match &self.0 {
            Part::Run(run) => Ok(Self(Part::Evidence(run.clone(), goal))),
            _ => unsupported(),
        }
    }

    pub(crate) fn matching(&self, plan: Plan) -> Result<Self> {
        match &self.0 {
            Part::Snapshot(view) => Ok(Self(Part::Rows(Rc::new(Answer {
                columns: plan.columns.clone(),
                op: Rows::Match(view.clone(), plan),
            })))),
            _ => unsupported(),
        }
    }

    pub(crate) fn project(&self, names: &[String]) -> Result<Self> {
        let Part::Rows(rows) = &self.0 else {
            return unsupported();
        };
        let slots = indices(&rows.columns, names)?;
        Ok(Self(Part::Rows(Rc::new(Answer {
            columns: names.to_vec(),
            op: Rows::Project(rows.clone(), slots),
        }))))
    }

    pub(crate) fn combine(&self, op: Operator, other: &Self) -> Result<Self> {
        match (&self.0, &other.0) {
            (Part::Graph(a), Part::Graph(b)) if op == Operator::Union => {
                let named = |g: &Graph| matches!(g, Graph::Raw(d, _) if d.dataset.named_graphs().len() != 0);
                if named(a) || named(b) {
                    return Err("graph union requires two single default graphs".into());
                }
                Ok(Self(Part::Graph(Rc::new(Graph::Union(
                    a.clone(),
                    b.clone(),
                )))))
            }
            (Part::Rows(a), Part::Rows(b)) => Ok(Self(Part::Rows(Rc::new(Answer {
                columns: crate::algebra::schema(op, &a.columns, &b.columns)?,
                op: Rows::Combine(op, a.clone(), b.clone()),
            })))),
            _ => unsupported(),
        }
    }

    pub(crate) fn columns(&self) -> Option<&[String]> {
        match &self.0 {
            Part::Rows(rows) => Some(&rows.columns),
            _ => None,
        }
    }

    pub(crate) fn why(&self, key: Key) -> Result<Self> {
        match &self.0 {
            Part::Rows(rows) => Ok(Self(Part::Why(rows.clone(), key))),
            _ => unsupported(),
        }
    }

    /// Translate the witnesses of an ordinary evaluation. The complete
    /// certificate is checked before it is returned.
    pub fn issue(&self, value: &Value) -> Result<Vec<u8>> {
        let lowered = Lowered::new(self)?;
        let (endpoints, proofs) = match (&lowered.root, path::evaluated(value)) {
            (Root::Path(node), Some(path)) => {
                path::proofs(&lowered, node, path)?.into_iter().unzip()
            }
            _ => (vec![], transcribe::proofs(&lowered, self, value)?),
        };
        if proofs.is_empty() {
            return Err("no positive witness to replay".into());
        }
        let wire = serde_json::to_vec(&Certificate {
            format: FORMAT.into(),
            question: lowered.digest(),
            endpoints,
            proofs,
        })
        .map_err(|e| e.to_string())?;
        lowered.verify(&wire, None)?;
        Ok(wire)
    }

    /// Check a certificate against raw facts. No rule closure and no query
    /// search takes part. Only an absent match is established by a scan.
    pub fn verify(&self, wire: &[u8]) -> Result<Json> {
        Lowered::new(self)?.verify(wire, None)
    }

    /// Verify a certificate and add each question the kernel answered to
    /// `cases`, for the Lean model. It keeps those before a rejection.
    pub fn export(&self, wire: &[u8], cases: &mut String) -> Result<Json> {
        Lowered::new(self)?.verify(wire, Some(cases))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
enum Instruction {
    /// One stated fact of a numbered source graph.
    Assume {
        graph: u32,
        fact: u32,
    },
    /// Two different terms, needed to count distinct values.
    Distinct([u32; 2]),
    /// Values for which a numbered exclusion has no match.
    Absent {
        exclusion: u32,
        values: Vec<u32>,
    },
    Apply {
        rule: u32,
        inputs: Vec<u32>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Certificate {
    format: String,
    question: String,
    /// For a path, the term that each proof reaches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    endpoints: Vec<u32>,
    proofs: Vec<Vec<Instruction>>,
}

impl Lowered {
    fn admit(&self, op: &Instruction, facts: &mut Vec<Atom>) -> Result<Step> {
        let known = |id: &u32| (*id as usize) < self.terms.len();
        let atom = match op {
            Instruction::Apply { rule, inputs } => {
                return Ok(Step::Apply {
                    rule: *rule,
                    inputs: inputs.clone(),
                });
            }
            Instruction::Assume { graph, fact } => {
                let source = self
                    .sources
                    .get(*graph as usize)
                    .ok_or("unknown source graph")?;
                let row = source.facts.get(*fact as usize).ok_or("unknown fact")?;
                ground(source.relation, row)
            }
            Instruction::Distinct([a, b]) => {
                if a == b || !known(a) || !known(b) {
                    return Err("expected two different known terms".into());
                }
                ground(lower::DISTINCT, &[*a, *b])
            }
            Instruction::Absent { exclusion, values } => {
                let e = self
                    .exclusions
                    .get(*exclusion as usize)
                    .ok_or("unknown exclusion")?;
                if values.len() != e.shared.len() || !values.iter().all(known) {
                    return Err("malformed exclusion".into());
                }
                if self.excluded(e)?.contains(values) {
                    return Err("an excluded match exists".into());
                }
                ground(e.relation, values)
            }
        };
        facts.push(atom);
        Ok(Step::Assume(facts.len() as u32 - 1))
    }

    fn verify(&self, wire: &[u8], mut cases: Option<&mut String>) -> Result<Json> {
        if wire.len() > MAX_BYTES {
            return Err("proof exceeds byte limit".into());
        }
        let cert: Certificate =
            serde_json::from_slice(wire).map_err(|e| format!("invalid proof: {e}"))?;
        if cert.format != FORMAT {
            return Err(format!("expected {FORMAT} for this program"));
        }
        if cert.question != self.digest() {
            return Err(
                "the program or its data changed since this proof was issued, or it answers another question"
                    .into(),
            );
        }
        let total = cert.proofs.iter().map(Vec::len).sum::<usize>();
        if cert.proofs.is_empty() || total > MAX_STEPS {
            return Err("missing evidence or proof budget exceeded".into());
        }
        let goals = self.goals(&cert)?;
        let theory = Theory::new(&self.rules).map_err(|e| e.to_string())?;
        let mut seen = BTreeSet::new();
        let mut matches = Vec::new();
        let mut absences = 0;
        for (proof, goal) in cert.proofs.iter().zip(&goals) {
            let mut facts = Vec::new();
            let steps = proof
                .iter()
                .map(|op| self.admit(op, &mut facts))
                .collect::<Result<Vec<_>>>()?;
            let answer = theory.check(&facts, goal, &steps);
            if let Some(cases) = cases.as_deref_mut() {
                Case {
                    kind: Kind::Check,
                    name: "certificate",
                    rules: &self.rules,
                    facts: &facts,
                    goal,
                    steps: &steps,
                }
                .write(cases, &answer);
            }
            let trace = answer.map_err(|e| e.to_string())?;
            absences += proof
                .iter()
                .filter(|op| matches!(op, Instruction::Absent { .. }))
                .count();
            let mut used = BTreeSet::new();
            for atom in &trace {
                self.well_formed(atom)?;
                if self.joins.contains_key(&atom.relation) {
                    used.insert(atom.clone());
                }
            }
            matches.push(
                used.iter()
                    .map(|atom| self.binding(&self.joins[&atom.relation], atom))
                    .collect::<Vec<_>>(),
            );
            if !seen.insert((goal, used)) {
                return Err("duplicate witness".into());
            }
        }
        let mut receipt = json!({
            "format": FORMAT, "question": cert.question, "steps": total,
            "proofs": cert.proofs.len(), "absences": absences,
        });
        if matches!(self.root, Root::Path(_)) {
            receipt["endpoints"] = goals.iter().map(|g| self.text(&g.terms[0])).collect();
            receipt["matches"] = json!(matches);
        } else if self.columns.is_empty() {
            receipt["goal"] = self.goal.terms.iter().map(|t| self.text(t)).collect();
        } else {
            receipt["selected"] = self.binding(&self.columns, &self.goal);
            receipt["matches"] = json!(matches);
        }
        Ok(receipt)
    }

    /// What each proof has to establish. A path has a list of endpoints, and
    /// every other question has one goal.
    fn goals(&self, cert: &Certificate) -> Result<Vec<Atom>> {
        if !matches!(self.root, Root::Path(_)) {
            if !cert.endpoints.is_empty() {
                return Err("only a path has endpoints".into());
            }
            return Ok(vec![self.goal.clone(); cert.proofs.len()]);
        }
        if cert.endpoints.len() != cert.proofs.len()
            || cert
                .endpoints
                .iter()
                .any(|&id| id as usize >= self.terms.len())
        {
            return Err("expected one known endpoint for each proof".into());
        }
        let goal = |&id| ground(self.goal.relation, &[id]);
        Ok(cert.endpoints.iter().map(goal).collect())
    }

    fn text(&self, t: &Term) -> Json {
        match t {
            Term::Constant(id) => json!(self.terms.value(*id).text()),
            Term::Slot(_) => unreachable!("replayed atoms are ground"),
        }
    }

    fn binding(&self, names: &[String], atom: &Atom) -> Json {
        names
            .iter()
            .zip(&atom.terms)
            .map(|(n, t)| (n.trim_start_matches('?').to_owned(), self.text(t)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    /// The kernel has no RDF term kinds. A rule must not put a literal in a
    /// subject or a predicate, and a rule program works with IRIs only.
    fn well_formed(&self, atom: &Atom) -> Result<()> {
        let Some(iris) = self.triples.get(&atom.relation) else {
            return Ok(());
        };
        let term = |i: usize| match atom.terms[i] {
            Term::Constant(id) => self.terms.value(id),
            Term::Slot(_) => unreachable!("replayed atoms are ground"),
        };
        let iri = |i| matches!(term(i), Ground::Iri(_));
        if (iri(0) || (!iris && term(0).text().starts_with("_:"))) && iri(1) && (!iris || iri(2)) {
            Ok(())
        } else {
            Err("a proof step is not an RDF triple".into())
        }
    }
}

fn ground(relation: u32, row: &[u32]) -> Atom {
    Atom {
        relation,
        terms: row.iter().copied().map(Term::Constant).collect(),
    }
}

/// Relation number to the names of its arguments.
type Names = HashMap<u32, Vec<String>>;

fn pick(row: &[u32], slots: &[usize]) -> Vec<u32> {
    select(row, slots)
}
