//! Paths as binary relations. A path starts from fixed subjects or from a
//! pattern, and each selection or relationship adds one relation. A closure
//! becomes the two usual rules, so a proof lists the edges it took.
use super::{
    Instruction, Part, Question, Result, Snapshot,
    lower::{Builder, RowNode, ViewNode, atom, triple},
    transcribe::{Reading, Writer},
    unsupported,
};
use crate::{
    Ground,
    algebra::{Plan, Step},
    program::{
        Value,
        traversal::{Op, Relation, Shape, Traversal},
    },
};
use ebo_core::Iri;
use ebo_kernel::{MAX_STEPS, Term};
use oxrdf::vocab::rdf;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
};

#[derive(Clone)]
pub(crate) enum Start {
    Given(Rc<BTreeSet<Ground>>),
    Class(Iri),
    Match(Plan),
}

#[derive(Clone)]
pub(crate) struct Path {
    view: Rc<Snapshot>,
    start: Start,
    links: Vec<Rc<Relation>>,
    shape: Option<Rc<Shape>>,
    blocked: BTreeSet<Iri>,
}

impl Path {
    pub fn shape(&self) -> Option<&Rc<Shape>> {
        self.shape.as_ref()
    }
}

impl Question {
    pub(crate) fn path(&self) -> Option<&Path> {
        match &self.0 {
            Part::Path(path) => Some(path),
            _ => None,
        }
    }

    /// Start a path in a graph or snapshot.
    pub(crate) fn start(self, start: Start) -> Result<Self> {
        let Part::Snapshot(view) = self.viewed()?.0 else {
            return unsupported();
        };
        // A selected schema can give each step another predicate.
        if view.shaped {
            return Err("a path in a snapshot with shapes has no proof replay yet".into());
        }
        Ok(Self(Part::Path(Rc::new(Path {
            view,
            start,
            links: vec![],
            shape: None,
            blocked: BTreeSet::new(),
        }))))
    }

    pub(crate) fn follow(&self, link: &Relation, shape: Option<Rc<Shape>>) -> Result<Self> {
        let Part::Path(path) = &self.0 else {
            return unsupported();
        };
        if let Some(p) = link.predicates.intersection(&path.blocked).next() {
            return Err(format!("this path may not read {p}"));
        }
        let mut path = Path::clone(path);
        path.links.push(Rc::new(link.clone()));
        path.shape = shape;
        Ok(Self(Part::Path(Rc::new(path))))
    }

    pub(crate) fn shaped(&self, shape: Rc<Shape>, blocked: BTreeSet<Iri>) -> Result<Self> {
        let Part::Path(path) = &self.0 else {
            return unsupported();
        };
        let mut path = Path::clone(path);
        path.shape = Some(shape);
        path.blocked.extend(blocked);
        Ok(Self(Part::Path(Rc::new(path))))
    }

    /// Ask why a path reaches its endpoints.
    pub(crate) fn reached(&self) -> Result<Self> {
        match &self.0 {
            Part::Path(path) if path.links.is_empty() && matches!(path.start, Start::Given(_)) => {
                Err("this path takes no step, so there is nothing to prove".into())
            }
            Part::Path(path) => Ok(Self(Part::Reached(path.clone()))),
            _ => unsupported(),
        }
    }
}

/// One relation of a path, with the argument order source and target.
pub struct Link {
    relation: u32,
    kind: LinkKind,
}

enum LinkKind {
    Rows(Rc<RowNode>),
    Reverse(Rc<Link>, u32),
    Then([Rc<Link>; 2], u32),
    Reach {
        input: Rc<Link>,
        first: u32,
        next: u32,
        idle: Option<Idle>,
    },
}

/// Why a term reaches itself without a step.
enum Idle {
    /// One rule for each declared term.
    Carrier(HashMap<u32, u32>),
    /// The term is a subject of the view or an end of an edge.
    Active {
        view: Rc<ViewNode>,
        subject: u32,
        ends: [u32; 2],
        over: Rc<Relation>,
    },
}

pub struct PathNode {
    pub relation: u32,
    start: StartNode,
    links: Vec<(Rc<Link>, u32)>,
}

enum StartNode {
    /// One rule for each given subject.
    Given(HashMap<u32, u32>),
    Rows(Rc<RowNode>),
}

fn pair(relation: u32, [a, b]: [u16; 2]) -> ebo_kernel::Atom {
    atom(relation, vec![Term::Slot(a), Term::Slot(b)])
}

impl Builder {
    pub fn path(&mut self, path: &Path) -> Result<PathNode> {
        let view = self.view(&path.view)?;
        let complete = path.view.complete.as_ref();
        let (mut relation, start) = match &path.start {
            Start::Given(terms) => {
                let relation = self.relation();
                let mut rules = HashMap::new();
                for term in terms.iter() {
                    let id = self.id(term);
                    let head = atom(relation, vec![Term::Constant(id)]);
                    rules.insert(id, self.rule(vec![], head)?);
                }
                (relation, StartNode::Given(rules))
            }
            Start::Class(class) => {
                let predicate = self.name(&rdf::TYPE.into_owned().into());
                let fact = vec![Term::Slot(0), predicate, self.name(class)];
                let names = vec!["?subject".to_owned()];
                let rows = self.leaf(
                    &view,
                    names.clone(),
                    vec![atom(view.relation, fact)],
                    vec![0],
                    names,
                )?;
                (rows.relation, StartNode::Rows(rows))
            }
            Start::Match(plan) => {
                let rows = self.plan(&view, complete, plan, &mut HashMap::new())?;
                (rows.relation, StartNode::Rows(rows))
            }
        };
        let mut memo = HashMap::new();
        let mut links = Vec::new();
        for link in &path.links {
            let link = self.link(&view, complete, link, &mut memo)?;
            let next = self.relation();
            let here = atom(relation, vec![Term::Slot(0)]);
            let rule = self.rule(
                vec![here, pair(link.relation, [0, 1])],
                atom(next, vec![Term::Slot(1)]),
            )?;
            relation = next;
            links.push((link, rule));
        }
        Ok(PathNode {
            relation,
            start,
            links,
        })
    }

    fn link(
        &mut self,
        view: &Rc<ViewNode>,
        complete: Option<&BTreeSet<Iri>>,
        link: &Relation,
        memo: &mut HashMap<*const Relation, Rc<Link>>,
    ) -> Result<Rc<Link>> {
        if let Some(node) = memo.get(&std::ptr::from_ref(link)) {
            return Ok(node.clone());
        }
        let node = match &link.op {
            Op::Edge(p) => {
                let fact = vec![Term::Slot(0), self.name(p), Term::Slot(1)];
                let names = vec!["?source".to_owned(), "?target".to_owned()];
                let rows = self.leaf(
                    view,
                    names.clone(),
                    vec![atom(view.relation, fact)],
                    vec![0, 1],
                    names,
                )?;
                Link {
                    relation: rows.relation,
                    kind: LinkKind::Rows(rows),
                }
            }
            Op::Pattern(plan) => {
                let rows = self.plan(view, complete, plan, &mut HashMap::new())?;
                Link {
                    relation: rows.relation,
                    kind: LinkKind::Rows(rows),
                }
            }
            Op::Reverse(input) => {
                let input = self.link(view, complete, input, memo)?;
                let relation = self.relation();
                let rule = self.rule(vec![pair(input.relation, [0, 1])], pair(relation, [1, 0]))?;
                Link {
                    relation,
                    kind: LinkKind::Reverse(input, rule),
                }
            }
            Op::Then(a, b) => {
                let a = self.link(view, complete, a, memo)?;
                let b = self.link(view, complete, b, memo)?;
                let relation = self.relation();
                let rule = self.rule(
                    vec![pair(a.relation, [0, 1]), pair(b.relation, [1, 2])],
                    pair(relation, [0, 2]),
                )?;
                Link {
                    relation,
                    kind: LinkKind::Then([a, b], rule),
                }
            }
            Op::Reach {
                input: over,
                reflexive,
                carrier,
            } => {
                let input = self.link(view, complete, over, memo)?;
                let relation = self.relation();
                let edge = pair(input.relation, [0, 1]);
                let first = self.rule(vec![edge.clone()], pair(relation, [0, 1]))?;
                let next = self.rule(
                    vec![pair(relation, [0, 1]), pair(input.relation, [1, 2])],
                    pair(relation, [0, 2]),
                )?;
                let idle = match carrier {
                    _ if !reflexive => None,
                    Some(terms) => {
                        let mut rules = HashMap::new();
                        for term in terms {
                            let id = self.id(term);
                            let head = atom(relation, vec![Term::Constant(id); 2]);
                            rules.insert(id, self.rule(vec![], head)?);
                        }
                        Some(Idle::Carrier(rules))
                    }
                    None => Some(Idle::Active {
                        view: view.clone(),
                        subject: self.rule(vec![triple(view.relation)], pair(relation, [0, 0]))?,
                        ends: [
                            self.rule(vec![edge.clone()], pair(relation, [0, 0]))?,
                            self.rule(vec![edge], pair(relation, [1, 1]))?,
                        ],
                        over: over.clone(),
                    }),
                };
                Link {
                    relation,
                    kind: LinkKind::Reach {
                        input,
                        first,
                        next,
                        idle,
                    },
                }
            }
        };
        let node = Rc::new(node);
        memo.insert(std::ptr::from_ref(link), node.clone());
        Ok(node)
    }
}

/// Prove every known endpoint once, then add further witnesses that fit.
pub fn proofs(
    lowered: &super::Lowered,
    node: &PathNode,
    path: &Traversal,
) -> Result<Vec<(u32, Vec<Instruction>)>> {
    if !path.valid() {
        return Err("this path breaks its contract, so it has no certificate".into());
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0;
    let most = path.keys.values().map(Vec::len).max().unwrap_or(0);
    'all: for nth in 0..most {
        for (place, (endpoint, proofs)) in path.keys.iter().enumerate() {
            let Some(proof) = proofs.get(nth) else {
                continue;
            };
            let mut writer = Writer::new(lowered, proof);
            let (id, step) = writer
                .walk(node, path, endpoint, proof)
                .ok_or("a witness of this path has no replay in the proof kernel")?;
            let (steps, matches) = writer.finish(step);
            if !seen.insert((id, matches)) {
                continue;
            }
            total += steps.len();
            if total > MAX_STEPS {
                if nth == 0 {
                    return Err(format!(
                        "this path reaches {} endpoints, whose proofs exceed the budget of {MAX_STEPS} steps",
                        path.keys.len()
                    ));
                }
                break 'all;
            }
            out.push((place, id, steps));
        }
    }
    out.sort_by_key(|(place, ..)| *place);
    Ok(out.into_iter().map(|(_, id, steps)| (id, steps)).collect())
}

/// A witness of a path is the list of its edges without the relations around
/// them. A reading gives the relations back.
struct Walk<'a> {
    proof: &'a [Step],
    path: &'a Traversal,
    /// Terms to try where a relation takes no step from an unknown source.
    near: BTreeSet<u32>,
}

impl Writer<'_> {
    fn walk(
        &mut self,
        node: &PathNode,
        path: &Traversal,
        endpoint: &Ground,
        proof: &[Step],
    ) -> Option<(u32, u32)> {
        let goal = self.id(endpoint)?;
        let mut near = BTreeSet::from([goal]);
        for found in proof.iter().filter_map(Step::body) {
            near.extend(found.terms().iter().filter_map(|(_, term)| self.id(term)));
        }
        let mut walk = Walk { proof, path, near };
        let mut here: Vec<Reading> = match &node.start {
            StartNode::Given(rules) => rules
                .iter()
                .filter_map(|(&id, &rule)| Some((0, vec![id], self.apply(rule, vec![])?)))
                .collect(),
            StartNode::Rows(rows) => self.rows(rows, proof, 0),
        };
        for (link, rule) in &node.links {
            let mut next = Vec::new();
            for (at, row, a) in here {
                for (end, _, b) in self.link(link, &mut walk, at, Some(row[0])) {
                    let step = self.apply(*rule, vec![a, b]);
                    next.extend(self.done(end, step));
                }
            }
            next.sort_unstable();
            next.dedup_by(|a, b| (a.0, &a.1) == (b.0, &b.1));
            here = next;
        }
        here.into_iter()
            .find(|(end, row, _)| *end == proof.len() && *row == [goal])
            .map(|(_, _, step)| (goal, step))
    }

    fn link(&mut self, link: &Link, walk: &mut Walk, at: usize, from: Option<u32>) -> Vec<Reading> {
        let mut out = match &link.kind {
            LinkKind::Rows(rows) => self.rows(rows, walk.proof, at),
            LinkKind::Reverse(input, rule) => {
                // The known source is a target inside.
                walk.near.extend(from);
                self.link(input, walk, at, None)
                    .into_iter()
                    .filter_map(|(end, _, step)| {
                        let step = self.apply(*rule, vec![step]);
                        self.done(end, step)
                    })
                    .collect()
            }
            LinkKind::Then([a, b], rule) => {
                let mut out = Vec::new();
                for (middle, row, left) in self.link(a, walk, at, from) {
                    for (end, _, right) in self.link(b, walk, middle, Some(row[1])) {
                        let step = self.apply(*rule, vec![left, right]);
                        out.extend(self.done(end, step));
                    }
                }
                out
            }
            LinkKind::Reach {
                input,
                first,
                next,
                idle,
            } => {
                let mut out = Vec::new();
                if let Some(idle) = idle {
                    let terms = from.map_or_else(|| walk.near.clone(), |x| [x].into());
                    for x in terms {
                        let step = self.idle(idle, input, walk.path, x);
                        out.extend(self.done(at, step));
                    }
                }
                // Later steps must use up the witness, so this ends.
                let mut seen = HashSet::new();
                let mut open: Vec<Reading> = Vec::new();
                for (end, _, edge) in self.link(input, walk, at, from) {
                    let step = self.apply(*first, vec![edge]);
                    open.extend(self.done(end, step));
                }
                while let Some((end, row, step)) = open.pop() {
                    if !seen.insert((end, row.clone())) {
                        continue;
                    }
                    if end < walk.proof.len() {
                        for (last, _, edge) in self.link(input, walk, end, Some(row[1])) {
                            let step = self.apply(*next, vec![step, edge]);
                            open.extend(self.done(last, step).filter(|_| last > end));
                        }
                    }
                    out.push((end, row, step));
                }
                out
            }
        };
        out.retain(|(_, row, _)| from.is_none_or(|x| row[0] == x));
        out.sort_unstable();
        out.dedup_by(|a, b| (a.0, &a.1) == (b.0, &b.1));
        out
    }

    fn idle(&mut self, idle: &Idle, input: &Link, path: &Traversal, x: u32) -> Option<u32> {
        match idle {
            Idle::Carrier(rules) => self.apply(*rules.get(&x)?, vec![]),
            Idle::Active {
                view,
                subject,
                ends,
                over,
            } => {
                if let Some((id, _)) = path
                    .view
                    .indexed_facts()
                    .find(|(_, fact)| self.id(fact.triple[0]) == Some(x))
                {
                    let step = self.visible(view, &path.view.trace(vec![id]))?;
                    return self.apply(*subject, vec![step]);
                }
                let edges = over.evaluate(&path.view, None).ok()?;
                let (ends, proof) = edges.keys.iter().find_map(|(key, proofs)| {
                    let side = key.iter().position(|end| self.id(end) == Some(x))?;
                    Some((ends[side], proofs.iter().next()?.to_vec()))
                })?;
                let mut walk = Walk {
                    proof: &proof,
                    path,
                    near: [x].into(),
                };
                for (end, row, step) in self.link(input, &mut walk, 0, None) {
                    if end == proof.len() && row.contains(&x) {
                        return self.apply(ends, vec![step]);
                    }
                }
                None
            }
        }
    }
}

/// The evaluated path, if an ordinary `why` returned one.
pub fn evaluated(value: &Value) -> Option<&Traversal> {
    match value {
        Value::Traversal(path) if path.explain => Some(path),
        _ => None,
    }
}
