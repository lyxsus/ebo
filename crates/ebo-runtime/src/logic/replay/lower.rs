//! Translate a question to one positive theory. Every graph, view and row
//! set becomes a relation, so facts of one snapshot cannot support another.
use super::{Answer, Graph, Names, Part, Question, Result, Rows, Run, Snapshot, ground};
use crate::{
    Ground,
    algebra::{Assertion, Operation, Operator, Origin, Plan, indices},
    graph::{Graph as Vocabulary, Terms},
    logic::{Part as Name, Policy},
    reason::{Regime, rules},
    view::Data,
};
use ebo_core::{Iri, Port};
use ebo_kernel::{Atom, MAX_WIDTH, Rule, Term};
use oxrdf::GraphName;
use std::{
    cell::OnceCell,
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

/// Holds for two terms exactly when they differ.
pub const DISTINCT: u32 = 0;

pub struct Source {
    data: Rc<Data>,
    name: GraphName,
    pub relation: u32,
    pub facts: Vec<[u32; 3]>,
    pub index: HashMap<[u32; 3], u32>,
}

pub struct GraphNode {
    pub relation: u32,
    pub kind: GraphKind,
}
pub enum GraphKind {
    Source(usize),
    Union([Rc<GraphNode>; 2], [u32; 2]),
    Concluded {
        view: Rc<ViewNode>,
        policy: Rc<Policy>,
        lift: u32,
        clauses: u32,
    },
}

pub struct ViewNode {
    pub relation: u32,
    pub graph: Rc<GraphNode>,
    pub profile: Regime,
    /// Absent when the view is the graph itself.
    pub lift: Option<u32>,
    pub rules: Vec<(&'static str, u32)>,
}

pub struct RowNode {
    pub relation: u32,
    pub columns: Vec<String>,
    pub kind: RowKind,
}
pub enum RowKind {
    Leaf {
        view: Rc<ViewNode>,
        variables: Vec<String>,
        atoms: Vec<Atom>,
        visible: Vec<usize>,
        join: u32,
        project: u32,
    },
    Project {
        input: Rc<RowNode>,
        slots: Vec<usize>,
        rule: u32,
    },
    Join([Rc<RowNode>; 2], u32),
    Union([Rc<RowNode>; 2], [u32; 2]),
    Except {
        left: Rc<RowNode>,
        exclusion: usize,
        shared: Vec<usize>,
        /// Pattern subtraction leaves an explicit step in each witness.
        marked: bool,
        rule: u32,
    },
    AtLeast {
        input: Rc<RowNode>,
        required: usize,
        by: Vec<usize>,
        distinct: usize,
        rule: u32,
    },
}

pub struct Exclusion {
    pub relation: u32,
    pub right: Rc<RowNode>,
    pub shared: Vec<usize>,
    pub found: OnceCell<Result<BTreeSet<Vec<u32>>>>,
}

pub enum Root {
    Rows(Rc<RowNode>),
    Fact(Rc<GraphNode>),
    Path(super::path::PathNode),
}

pub struct Lowered {
    pub terms: Terms,
    pub rules: Vec<Rule>,
    pub sources: Vec<Source>,
    pub exclusions: Vec<Exclusion>,
    /// Relations of RDF triples. The flag restricts all terms to IRIs.
    pub triples: HashMap<u32, bool>,
    /// Relations of complete pattern matches, before any column is hidden.
    pub joins: Names,
    pub goal: Atom,
    pub columns: Vec<String>,
    pub root: Root,
    places: OnceCell<HashMap<Place, [u32; 3]>>,
}

/// Where a fact stands in its source, with its predicate.
type Place = (String, Vec<usize>, Vec<ebo_syntax::TextRange>, u32);

fn place(origin: &Origin, predicate: u32) -> Place {
    // A graph literal counts its evaluations, which differ between runs.
    let source = origin.source.split(" scope ").next().unwrap_or_default();
    (
        source.to_owned(),
        origin.events.clone(),
        origin.ranges.clone(),
        predicate,
    )
}

pub fn blank(term: &Ground) -> bool {
    matches!(term, Ground::Other(s) if s.starts_with("_:"))
}

fn slot(i: usize) -> Result<Term> {
    if i >= MAX_WIDTH {
        return Err(WIDTH.into());
    }
    Ok(Term::Slot(i as u16))
}

fn slots(items: impl IntoIterator<Item = usize>) -> Result<Vec<Term>> {
    items.into_iter().map(slot).collect()
}

const WIDTH: &str = "this pattern or threshold exceeds the proof width of 256";

pub(super) fn atom(relation: u32, terms: Vec<Term>) -> Atom {
    Atom { relation, terms }
}

pub(super) fn triple(relation: u32) -> Atom {
    atom(relation, [0, 1, 2].map(Term::Slot).to_vec())
}

/// Shared parts of a question are translated once. Addresses are stable while
/// the question is borrowed.
#[derive(Default)]
pub(super) struct Builder {
    terms: Terms,
    rules: Vec<Rule>,
    sources: Vec<Source>,
    exclusions: Vec<Exclusion>,
    triples: HashMap<u32, bool>,
    joins: Names,
    relations: u32,
    raw: HashMap<(*const Data, GraphName), Rc<GraphNode>>,
    graphs: HashMap<*const Graph, Rc<GraphNode>>,
    views: HashMap<*const Snapshot, Rc<ViewNode>>,
    runs: HashMap<*const Run, Rc<GraphNode>>,
    answers: HashMap<*const Answer, Rc<RowNode>>,
}

impl Builder {
    pub(super) fn id(&mut self, term: &Ground) -> u32 {
        self.terms.add(term.clone())
    }

    pub(super) fn name(&mut self, iri: &Iri) -> Term {
        Term::Constant(self.id(&Ground::Iri(iri.clone())))
    }

    pub(super) fn relation(&mut self) -> u32 {
        self.relations += 1;
        self.relations
    }

    pub(super) fn rule(&mut self, body: Vec<Atom>, head: Atom) -> Result<u32> {
        if body.len() > MAX_WIDTH {
            return Err(WIDTH.into());
        }
        self.rules.push(Rule { body, head });
        Ok(self.rules.len() as u32 - 1)
    }

    fn source(&mut self, data: &Rc<Data>, name: &GraphName) -> Result<Rc<GraphNode>> {
        let key = (Rc::as_ptr(data), name.clone());
        if let Some(node) = self.raw.get(&key) {
            return Ok(node.clone());
        }
        let graph = data
            .dataset
            .graph(name)
            .ok_or_else(|| format!("missing graph {name}"))?;
        let facts: Vec<[u32; 3]> = graph
            .triples()
            .map(|t| {
                [
                    oxrdf::Term::from(t.subject).into(),
                    oxrdf::Term::from(t.predicate).into(),
                    t.object.into_owned().into(),
                ]
                .map(|g: Ground| self.id(&g))
            })
            .collect();
        let relation = self.relation();
        self.triples.insert(relation, false);
        self.sources.push(Source {
            data: data.clone(),
            name: name.clone(),
            relation,
            index: facts.iter().zip(0..).map(|(f, i)| (*f, i)).collect(),
            facts,
        });
        let node = Rc::new(GraphNode {
            relation,
            kind: GraphKind::Source(self.sources.len() - 1),
        });
        self.raw.insert(key, node.clone());
        Ok(node)
    }

    fn graph(&mut self, graph: &Rc<Graph>) -> Result<Rc<GraphNode>> {
        if let Some(node) = self.graphs.get(&Rc::as_ptr(graph)) {
            return Ok(node.clone());
        }
        let node = match graph.as_ref() {
            Graph::Raw(data, name) => self.source(data, name)?,
            Graph::Concluded(run) => self.run(run)?,
            Graph::Union(a, b) => {
                let parts = [self.graph(a)?, self.graph(b)?];
                let relation = self.relation();
                self.triples.insert(relation, false);
                let rules = [
                    self.rule(vec![triple(parts[0].relation)], triple(relation))?,
                    self.rule(vec![triple(parts[1].relation)], triple(relation))?,
                ];
                Rc::new(GraphNode {
                    relation,
                    kind: GraphKind::Union(parts, rules),
                })
            }
        };
        self.graphs.insert(Rc::as_ptr(graph), node.clone());
        Ok(node)
    }

    pub(super) fn view(&mut self, view: &Rc<Snapshot>) -> Result<Rc<ViewNode>> {
        if let Some(node) = self.views.get(&Rc::as_ptr(view)) {
            return Ok(node.clone());
        }
        let graph = self.graph(&view.graph)?;
        let node = if view.profile == Regime::None {
            ViewNode {
                relation: graph.relation,
                graph,
                profile: Regime::None,
                lift: None,
                rules: vec![],
            }
        } else {
            let relation = self.relation();
            self.triples.insert(relation, false);
            let lift = self.rule(vec![triple(graph.relation)], triple(relation))?;
            // The closed rule table belongs to the host, like a parser.
            let mut names = Vocabulary::empty();
            let table = rules::table(&mut names, view.profile);
            let mut list = Vec::new();
            for r in &table {
                let Some(head) = &r.head else { continue };
                let mut lower = |a: &rules::Atom| {
                    atom(
                        relation,
                        a.iter()
                            .map(|s| match s {
                                rules::Slot::Var(i) => Term::Slot(*i as u16),
                                rules::Slot::Fixed(i) => {
                                    Term::Constant(self.id(names.terms.value(*i)))
                                }
                            })
                            .collect(),
                    )
                };
                let (body, head) = (r.body.iter().map(&mut lower).collect(), lower(head));
                list.push((r.name, self.rule(body, head)?));
            }
            ViewNode {
                relation,
                graph,
                profile: view.profile,
                lift: Some(lift),
                rules: list,
            }
        };
        let node = Rc::new(node);
        self.views.insert(Rc::as_ptr(view), node.clone());
        Ok(node)
    }

    fn run(&mut self, run: &Rc<Run>) -> Result<Rc<GraphNode>> {
        if let Some(node) = self.runs.get(&Rc::as_ptr(run)) {
            return Ok(node.clone());
        }
        let view = self.view(&run.view)?;
        let relation = self.relation();
        self.triples.insert(relation, true);
        let lift = self.rule(vec![triple(view.relation)], triple(relation))?;
        let clauses = lift + 1;
        for clause in run.policy.rules() {
            let mut vars = HashMap::new();
            let mut lower = |t: &crate::logic::Template| {
                atom(
                    relation,
                    t.iter()
                        .map(|part| match part {
                            Name::Name(n) => self.name(n),
                            Name::Var(v) => {
                                let next = vars.len() as u16;
                                Term::Slot(*vars.entry(v.clone()).or_insert(next))
                            }
                        })
                        .collect(),
                )
            };
            let (body, head) = (
                clause.body().iter().map(&mut lower).collect(),
                lower(clause.head()),
            );
            self.rule(body, head)?;
        }
        let node = Rc::new(GraphNode {
            relation,
            kind: GraphKind::Concluded {
                view,
                policy: run.policy.clone(),
                lift,
                clauses,
            },
        });
        self.runs.insert(Rc::as_ptr(run), node.clone());
        Ok(node)
    }

    fn answer(&mut self, rows: &Rc<Answer>) -> Result<Rc<RowNode>> {
        if let Some(node) = self.answers.get(&Rc::as_ptr(rows)) {
            return Ok(node.clone());
        }
        let node = match &rows.op {
            Rows::Match(view, plan) => {
                let node = self.view(view)?;
                self.plan(&node, view.complete.as_ref(), plan, &mut HashMap::new())?
            }
            Rows::Project(input, slots) => {
                let input = self.answer(input)?;
                self.project(input, slots)?
            }
            Rows::Combine(op, a, b) => {
                let (a, b) = (self.answer(a)?, self.answer(b)?);
                self.combine(*op, a, b, false)?
            }
        };
        self.answers.insert(Rc::as_ptr(rows), node.clone());
        Ok(node)
    }

    pub(super) fn plan(
        &mut self,
        view: &Rc<ViewNode>,
        complete: Option<&BTreeSet<Iri>>,
        plan: &Plan,
        memo: &mut HashMap<*const Operation, Rc<RowNode>>,
    ) -> Result<Rc<RowNode>> {
        let id = Rc::as_ptr(&plan.op);
        if let Some(node) = memo.get(&id) {
            return Ok(node.clone());
        }
        let node = match plan.op.as_ref() {
            Operation::Leaf { pattern, .. } => {
                let variables = pattern.variables().to_vec();
                let mut atoms = Vec::new();
                for a in pattern.atoms() {
                    let mut port = |p: &Port| match p {
                        Port::Slot(i) => slot(*i),
                        Port::Constant(g) => Ok(Term::Constant(self.id(g))),
                    };
                    let (s, o) = (port(&a.subject.value)?, port(&a.object.value)?);
                    let p = self.name(&a.predicate.value);
                    atoms.push(atom(view.relation, vec![s, p, o]));
                }
                let visible: Vec<_> = pattern.columns().iter().map(|c| c.slot.value).collect();
                self.leaf(view, variables, atoms, visible, plan.columns.clone())?
            }
            Operation::Project(input, slots) => {
                let input = self.plan(view, complete, input, memo)?;
                self.project(input, slots)?
            }
            Operation::Combine(op, a, b) => {
                let left = self.plan(view, complete, a, memo)?;
                let right = self.plan(view, complete, b, memo)?;
                if *op == Operator::Minus
                    && let Some(known) = complete
                {
                    let mut used = BTreeSet::new();
                    predicates(b, &mut used);
                    if let Some(open) = used.difference(known).next() {
                        return Err(format!(
                            "an exclusion needs a snapshot that is complete for {open}"
                        ));
                    }
                }
                self.combine(*op, left, right, true)?
            }
            Operation::AtLeast {
                input,
                required,
                by,
                distinct,
            } => {
                let input = self.plan(view, complete, input, memo)?;
                self.threshold(input, *required, by, *distinct)?
            }
        };
        memo.insert(id, node.clone());
        Ok(node)
    }

    pub(super) fn leaf(
        &mut self,
        view: &Rc<ViewNode>,
        variables: Vec<String>,
        atoms: Vec<Atom>,
        visible: Vec<usize>,
        columns: Vec<String>,
    ) -> Result<Rc<RowNode>> {
        let all = self.relation();
        self.joins.insert(all, variables.clone());
        let whole = atom(all, slots(0..variables.len())?);
        let relation = self.relation();
        let join = self.rule(atoms.clone(), whole.clone())?;
        let project = self.rule(vec![whole], atom(relation, slots(visible.iter().copied())?))?;
        Ok(Rc::new(RowNode {
            relation,
            columns,
            kind: RowKind::Leaf {
                view: view.clone(),
                variables,
                atoms,
                visible,
                join,
                project,
            },
        }))
    }

    fn project(&mut self, input: Rc<RowNode>, visible: &[usize]) -> Result<Rc<RowNode>> {
        let relation = self.relation();
        let rule = self.rule(
            vec![atom(input.relation, slots(0..input.columns.len())?)],
            atom(relation, slots(visible.iter().copied())?),
        )?;
        Ok(Rc::new(RowNode {
            relation,
            columns: crate::algebra::select(&input.columns, visible),
            kind: RowKind::Project {
                input,
                slots: visible.to_vec(),
                rule,
            },
        }))
    }

    /// Columns with the same name are equal. All others stay independent.
    fn combine(
        &mut self,
        op: Operator,
        left: Rc<RowNode>,
        right: Rc<RowNode>,
        marked: bool,
    ) -> Result<Rc<RowNode>> {
        let mut columns = left.columns.clone();
        for c in &right.columns {
            if !columns.contains(c) {
                columns.push(c.clone());
            }
        }
        let place = |names: &[String]| {
            slots(
                names
                    .iter()
                    .map(|c| columns.iter().position(|k| k == c).unwrap()),
            )
        };
        let a = atom(left.relation, place(&left.columns)?);
        let b = atom(right.relation, place(&right.columns)?);
        let relation = self.relation();
        let kind = match op {
            Operator::Join => {
                let head = atom(relation, slots(0..columns.len())?);
                let rule = self.rule(vec![a, b], head)?;
                RowKind::Join([left, right], rule)
            }
            Operator::Union => {
                let head = atom(relation, slots(0..left.columns.len())?);
                let rules = [self.rule(vec![a], head.clone())?, self.rule(vec![b], head)?];
                columns.truncate(left.columns.len());
                RowKind::Union([left, right], rules)
            }
            Operator::Minus => {
                let common: Vec<_> = right
                    .columns
                    .iter()
                    .filter(|c| left.columns.contains(c))
                    .cloned()
                    .collect();
                let shared = indices(&left.columns, &common)?;
                let absent = self.relation();
                let gap = atom(absent, slots(shared.iter().copied())?);
                self.exclusions.push(Exclusion {
                    relation: absent,
                    shared: indices(&right.columns, &common)?,
                    right,
                    found: OnceCell::new(),
                });
                columns.truncate(left.columns.len());
                let head = atom(relation, slots(0..columns.len())?);
                let rule = self.rule(vec![a, gap], head)?;
                RowKind::Except {
                    left,
                    exclusion: self.exclusions.len() - 1,
                    shared,
                    marked,
                    rule,
                }
            }
        };
        Ok(Rc::new(RowNode {
            relation,
            columns,
            kind,
        }))
    }

    /// Require one input row per counted value and a proof for each pair of
    /// values that they differ.
    fn threshold(
        &mut self,
        input: Rc<RowNode>,
        required: usize,
        by: &[usize],
        distinct: usize,
    ) -> Result<Rc<RowNode>> {
        if required.saturating_mul(required) > 2 * MAX_WIDTH {
            return Err(format!(
                "proof replay supports atLeast thresholds up to 22, not {required}"
            ));
        }
        let width = input.columns.len();
        let term = |copy: usize, column: usize| match by.iter().position(|&b| b == column) {
            Some(i) => slot(i),
            None => slot(by.len() + copy * width + column),
        };
        let mut body = Vec::new();
        for copy in 0..required {
            let terms = (0..width).map(|c| term(copy, c)).collect::<Result<_>>()?;
            body.push(atom(input.relation, terms));
        }
        for i in 0..required {
            for j in i + 1..required {
                body.push(atom(DISTINCT, vec![term(i, distinct)?, term(j, distinct)?]));
            }
        }
        let relation = self.relation();
        let rule = self.rule(body, atom(relation, slots(0..by.len())?))?;
        Ok(Rc::new(RowNode {
            relation,
            columns: crate::algebra::select(&input.columns, by),
            kind: RowKind::AtLeast {
                input,
                required,
                by: by.to_vec(),
                distinct,
                rule,
            },
        }))
    }
}

fn predicates(plan: &Plan, out: &mut BTreeSet<Iri>) {
    match plan.op.as_ref() {
        Operation::Leaf { pattern, .. } => {
            out.extend(pattern.atoms().iter().map(|a| a.predicate.value.clone()))
        }
        Operation::Project(input, _) | Operation::AtLeast { input, .. } => predicates(input, out),
        Operation::Combine(_, a, b) => {
            predicates(a, out);
            predicates(b, out);
        }
    }
}

impl Lowered {
    pub fn new(question: &Question) -> Result<Self> {
        let mut b = Builder::default();
        let (root, goal, columns) = match &question.0 {
            Part::Why(rows, key) => {
                let node = b.answer(rows)?;
                let key: Vec<_> = key.iter().map(|t| b.id(t)).collect();
                let goal = ground(node.relation, &key);
                (Root::Rows(node), goal, rows.columns.clone())
            }
            Part::Evidence(run, row) => {
                let node = b.run(run)?;
                let row = row.each_ref().map(|n| b.id(&Ground::Iri(n.clone())));
                let goal = ground(node.relation, &row);
                (Root::Fact(node), goal, vec![])
            }
            Part::Reached(path) => {
                let node = b.path(path)?;
                // The certificate names the endpoints, so the goal stays open.
                let goal = atom(node.relation, vec![Term::Slot(0)]);
                (Root::Path(node), goal, vec![])
            }
            _ => {
                return Err(format!(
                    "expected the result of why or evidenceFor, got {}",
                    question.kind()
                ));
            }
        };
        Ok(Self {
            terms: b.terms,
            rules: b.rules,
            sources: b.sources,
            exclusions: b.exclusions,
            triples: b.triples,
            joins: b.joins,
            goal,
            columns,
            root,
            places: OnceCell::new(),
        })
    }

    /// The fact with blank nodes that an assertion of another run stands for.
    pub fn counterpart(&self, a: &Assertion) -> Option<&[u32; 3]> {
        let places = self.places.get_or_init(|| {
            let mut places = HashMap::new();
            for source in &self.sources {
                let label = Rc::from(source.data.source.as_str());
                let graph = source.data.dataset.graph(&source.name);
                let rows = graph
                    .into_iter()
                    .flat_map(|g| g.rows().map(move |r| (g, r)));
                for ((graph, row), fact) in rows.zip(&source.facts) {
                    if ![fact[0], fact[2]]
                        .iter()
                        .any(|&id| blank(self.terms.value(id)))
                    {
                        continue;
                    }
                    for origin in source.data.origins(&source.name, graph, row, &label) {
                        places.entry(place(&origin, fact[1])).or_insert(*fact);
                    }
                }
            }
            places
        });
        if places.is_empty() {
            return None;
        }
        let predicate = self.terms.lookup(&a.triple[1])?;
        a.origins
            .iter()
            .find_map(|origin| places.get(&place(origin, predicate)))
    }

    /// Commit to every rule, source fact and term of the question. Blank
    /// labels are random in each run, so they count by first occurrence.
    pub fn digest(&self) -> String {
        fn number(out: &mut Vec<u8>, n: usize) {
            out.extend((n as u64).to_le_bytes());
        }
        fn atom(out: &mut Vec<u8>, a: &Atom) {
            number(out, a.relation as usize);
            number(out, a.terms.len());
            for t in &a.terms {
                match t {
                    Term::Constant(c) => number(out, *c as usize),
                    // The wire namespace is 64-bit even on wasm32.
                    // Keep the original eight bytes and avoid a usize shift.
                    Term::Slot(s) => out.extend(slot_digest_bytes(*s as u64)),
                }
            }
        }
        let mut out = super::FORMAT.as_bytes().to_vec();
        let mut blanks = HashMap::new();
        number(&mut out, self.terms.len());
        for id in 0..self.terms.len() {
            let term = self.terms.value(id as u32);
            let (tag, text) = match term {
                Ground::Iri(i) => (0, i.as_str().to_owned()),
                Ground::Other(s) if s.starts_with("_:") || s.starts_with("<<") => {
                    (1, anonymous(s, &mut blanks))
                }
                Ground::Other(s) => (1, s.to_string()),
            };
            number(&mut out, tag);
            number(&mut out, text.len());
            out.extend(text.as_bytes());
        }
        number(&mut out, self.sources.len());
        for source in &self.sources {
            number(&mut out, source.relation as usize);
            number(&mut out, source.facts.len());
            for id in source.facts.iter().flatten() {
                out.extend(id.to_le_bytes());
            }
        }
        number(&mut out, self.rules.len());
        for rule in &self.rules {
            number(&mut out, rule.body.len());
            for a in rule.body.iter().chain([&rule.head]) {
                atom(&mut out, a);
            }
        }
        number(&mut out, self.exclusions.len());
        for e in &self.exclusions {
            number(&mut out, e.relation as usize);
            number(&mut out, e.right.relation as usize);
            e.shared.iter().for_each(|&i| number(&mut out, i));
        }
        atom(&mut out, &self.goal);
        for c in &self.columns {
            number(&mut out, c.len());
            out.extend(c.as_bytes());
        }
        ebo_modules::content_id(&out)
    }
}

fn anonymous(text: &str, seen: &mut HashMap<String, usize>) -> String {
    let mut parts = text.split("_:");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(part.len());
        let next = seen.len();
        let id = *seen.entry(part[..end].to_owned()).or_insert(next);
        out.push_str(&format!("_:{id}{}", &part[end..]));
    }
    out
}

// Slots occupy a separate namespace above every u32 constant ID.
fn slot_digest_bytes(slot: u64) -> [u8; 8] {
    (slot + (1_u64 << 40)).to_le_bytes()
}

#[cfg(test)]
mod digest_tests {
    use super::slot_digest_bytes;

    #[test]
    fn slot_digest_uses_fixed_width_namespace() {
        assert_eq!(slot_digest_bytes(0), [0, 0, 0, 0, 0, 1, 0, 0]);
        assert_eq!(slot_digest_bytes(257), [1, 1, 0, 0, 0, 1, 0, 0]);
        assert_ne!(slot_digest_bytes(0), (u32::MAX as u64).to_le_bytes());
    }
}
