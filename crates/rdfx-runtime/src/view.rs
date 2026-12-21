//! A graph view is built once per snapshot and shared by all pattern leaves.
use crate::{
    Condition, Graph, Ground,
    algebra::{Assertion, Obligation, Operation, Origin, Plan, Rows, Step},
    algebra::{MAX_PROOF_STEPS, PROOF_LIMIT},
    join::visit_while,
    reason::{Arena, Fact, Fault, Regime, Trace, fact_id},
    types::{Contract, Status},
};
use oxrdf::{
    BlankNode, GraphName, NamedOrBlankNode, Term, Triple,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use rdfx_core::{Iri, Pattern};
use rdfx_data::Dataset;
use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone)]
pub struct Data {
    pub source: String,
    pub dataset: Dataset,
    original: Option<Rc<str>>,
    events: Rc<HashMap<Triple, Vec<usize>>>,
    origins: Rc<HashMap<Triple, Vec<Rc<Origin>>>>,
}

impl Data {
    pub fn new(source: String, dataset: Dataset) -> Self {
        Self {
            source,
            dataset,
            original: None,
            events: Rc::default(),
            origins: Rc::default(),
        }
    }

    pub fn load(source: &str, bytes: &[u8]) -> Result<Self, String> {
        let mut events = HashMap::<Triple, Vec<usize>>::new();
        let dataset = if source.ends_with(".rdfx") {
            let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
            Dataset::parse(text).map_err(|d| format!("[{}] {}", d.code, d.message))?
        } else {
            let mut blanks = HashMap::new();
            let triples = TurtleParser::new()
                .for_slice(bytes)
                .enumerate()
                .map(|(i, event)| {
                    let mut t = event.map_err(|e| format!("invalid Turtle ({e})"))?;
                    scope(&mut t, &mut blanks);
                    events.entry(t.clone()).or_default().push(i + 1);
                    Ok(t)
                })
                .collect::<Result<Vec<_>, String>>()?;
            Dataset::from_triples(triples)
        };
        Ok(Self {
            source: format!("{}@{}", source, rdfx_modules::content_id(bytes)),
            dataset,
            events: Rc::new(events),
            original: None,
            origins: Rc::default(),
        })
    }

    fn origins(&self, graph: &rdfx_data::Graph, t: &Triple, source: &Rc<str>) -> Vec<Rc<Origin>> {
        self.origins.get(t).cloned().unwrap_or_else(|| {
            vec![Rc::new(Origin {
                source: self.original.clone().unwrap_or_else(|| source.clone()),
                events: self.events.get(t).cloned().unwrap_or_default(),
                ranges: graph.origins(t).to_vec(),
            })]
        })
    }

    /// Set union keeps a shared blank node shared. Independently loaded
    /// blank nodes already carry distinct identities.
    pub fn union(&self, other: &Data) -> Result<Self, String> {
        let mut origins = HashMap::<Triple, Vec<Rc<Origin>>>::new();
        for data in [self, other] {
            if data.dataset.named_graphs().len() != 0 {
                return Err("graph union requires two single default graphs".into());
            }
            let source = Rc::from(data.source.as_str());
            let g = data.dataset.default_graph();
            for t in g.triples() {
                let all = origins.entry(t.clone()).or_default();
                for origin in data.origins(g, t, &source) {
                    if !all.iter().any(|old| old.source == origin.source) {
                        all.push(origin)
                    }
                }
            }
        }
        Ok(Self {
            source: format!("({} | {})", self.source, other.source),
            original: None,
            dataset: Dataset::from_triples(
                self.dataset
                    .default_graph()
                    .triples()
                    .chain(other.dataset.default_graph().triples())
                    .cloned(),
            ),
            origins: Rc::new(origins),
            events: Rc::default(),
        })
    }

    pub fn difference(&self, other: &Data) -> Result<Self, String> {
        if self.dataset.named_graphs().len() != 0 {
            return Err("graph subtraction requires two single default graphs".into());
        }
        self.remove(&GraphName::DefaultGraph, other)
    }

    pub(crate) fn remove(&self, name: &GraphName, other: &Data) -> Result<Self, String> {
        let dataset = self
            .dataset
            .difference_at(name, &other.dataset)
            .ok_or("select an existing graph and a single default graph delta")?;
        Ok(Self {
            source: format!("({} {name} - {})", self.source, other.source),
            original: Some(
                self.original
                    .clone()
                    .unwrap_or_else(|| Rc::from(self.source.as_str())),
            ),
            dataset,
            events: self.events.clone(),
            origins: self.origins.clone(),
        })
    }
}

// Turtle reader labels belong to one parse, including inside quoted triples.
fn scope(t: &mut Triple, names: &mut HashMap<BlankNode, BlankNode>) {
    if let NamedOrBlankNode::BlankNode(b) = &mut t.subject {
        *b = names.entry(b.clone()).or_default().clone();
    }
    match &mut t.object {
        Term::BlankNode(b) => *b = names.entry(b.clone()).or_default().clone(),
        Term::Triple(inner) => scope(inner, names),
        _ => (),
    }
}

pub struct View {
    pub data: Rc<Data>,
    pub profile: Regime,
    pub name: GraphName,
    pub complete: BTreeSet<Iri>,
    graph: Graph,
    identity: Rc<str>,
    arena: Rc<Arena>,
    visible: Option<Rc<[usize]>>,
}

impl View {
    pub fn new(
        data: Rc<Data>,
        profile: impl Into<Regime>,
        name: GraphName,
        complete: BTreeSet<Iri>,
    ) -> Result<Self, Fault> {
        let profile = profile.into();
        let source = Rc::from(data.source.as_str());
        let selected = data.dataset.graph(&name).ok_or_else(|| {
            Fault::new("P001", format!("missing graph {name} in {}", data.source))
        })?;
        let mut graph = Graph::empty();
        let mut assertions = Vec::with_capacity(selected.triples().len());
        for t in selected.triples() {
            graph.add(t.clone());
            let triple =
                graph.occurrences[assertions.len()].map(|id| graph.terms.value(id).clone());
            let origins = data.origins(selected, t, &source);
            assertions.push(Rc::new(Assertion {
                triple,
                events: origins
                    .iter()
                    .flat_map(|o| o.events.iter().copied())
                    .collect(),
                ranges: origins
                    .iter()
                    .flat_map(|o| o.ranges.iter().copied())
                    .collect(),
                origins,
            }));
        }
        let mut arena = Arena::seed(assertions);
        arena.close(&mut graph, profile)?;
        let identity = format!("{} {name} {}", data.source, profile.name()).into();
        Ok(Self {
            data,
            profile,
            name,
            complete,
            graph,
            identity,
            arena: Rc::new(arena),
            visible: None,
        })
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn facts(&self) -> impl ExactSizeIterator<Item = &Fact> {
        self.indexed_facts().map(|(_, fact)| fact)
    }

    pub(crate) fn indexed_facts(&self) -> impl ExactSizeIterator<Item = (usize, &Fact)> {
        let len = self
            .visible
            .as_ref()
            .map_or(self.arena.facts().len(), |ids| ids.len());
        (0..len).map(move |i| {
            let id = self.visible.as_ref().map_or(i, |ids| ids[i]);
            (id, self.fact(id))
        })
    }

    /// Lazily expose materialized conclusions and their support for tools.
    pub fn inferred(&self) -> impl Iterator<Item = (&Fact, Trace)> {
        self.indexed_facts()
            .filter(|(_, fact)| matches!(fact.basis, crate::reason::Basis::Derived { .. }))
            .map(move |(id, fact)| (fact, self.trace(vec![id])))
    }

    pub(crate) fn fact(&self, id: usize) -> &Fact {
        &self.arena.facts()[id]
    }

    pub fn is_canonical(&self) -> bool {
        self.visible.is_some()
    }

    /// Equality propagation has already generated the representative fact.
    /// Hide nonrepresentative IRIs in a separate index. The evidence can
    /// still refer to every original assertion. Blank nodes are never folded.
    pub fn canonicalize(&self) -> Result<Self, Fault> {
        if self.profile != Regime::OwlRl {
            return Err(Fault::new("I003", "canonicalize expects an owlRL snapshot"));
        }
        let mut hidden = BTreeSet::new();
        for f in self.arena.facts() {
            let [s, p, o] = &f.triple;
            if p.text() == "http://www.w3.org/2002/07/owl#sameAs"
                && matches!((s, o), (Ground::Iri(_), Ground::Iri(_)))
                && s > o
            {
                hidden.insert(s);
            }
        }
        let mut graph = Graph::empty();
        let mut visible = Vec::new();
        for (id, f) in self.arena.facts().iter().enumerate() {
            if f.triple.iter().any(|t| hidden.contains(t)) {
                continue;
            }
            let row = f.triple.each_ref().map(|t| graph.terms.add(t.clone()));
            graph.index.insert(row, crate::graph::Support::Derived(id));
            visible.push(id);
        }
        Ok(Self {
            data: self.data.clone(),
            profile: self.profile,
            name: self.name.clone(),
            complete: self.complete.clone(),
            graph,
            arena: self.arena.clone(),
            visible: Some(visible.into()),
            identity: format!("{} canonical IRIs", self.identity).into(),
        })
    }

    /// Extract just the original assertions of this graph. A named graph
    /// becomes a default graph for explicit union with another selection.
    pub fn asserted(&self) -> Data {
        let selected = self.data.dataset.graph(&self.name).unwrap();
        let source = Rc::from(format!("{} {}", self.data.source, self.name));
        let origins = selected
            .triples()
            .map(|t| (t.clone(), self.data.origins(selected, t, &source)))
            .collect();
        Data {
            source: format!("asserted({})", self.identity),
            original: None,
            dataset: Dataset::from_triples(selected.triples().cloned()),
            events: Rc::default(),
            origins: Rc::new(origins),
        }
    }

    pub(crate) fn trace(&self, ids: Vec<usize>) -> Trace {
        self.arena.trace(ids)
    }

    /// Query a bounded bucket without losing the supporting fact identifiers.
    pub(crate) fn edges(
        &self,
        s: Option<&Ground>,
        p: &str,
        o: Option<&Ground>,
    ) -> impl Iterator<Item = (usize, &Fact)> + use<'_> {
        let terms = &self.graph.terms;
        let pred = Arc::new(oxrdf::NamedNode::new_unchecked(p));
        let bucket = || {
            let p = terms.id(&pred)?;
            let s = if let Some(t) = s {
                Some(terms.lookup(t)?)
            } else {
                None
            };
            let o = if let Some(t) = o {
                Some(terms.lookup(t)?)
            } else {
                None
            };
            Some(self.graph.index.bucket(s, p, o))
        };
        bucket().unwrap_or_default().iter().map(|row| {
            let id = fact_id(&self.graph, row).unwrap();
            (id, self.fact(id))
        })
    }

    pub fn evaluate(&self, plan: &Plan) -> Result<Rows, Fault> {
        // Every operation remains live in the input plan. Pointer identity
        // therefore keys this one evaluation only. Each use still has its
        // own witness position and may choose any compatible assignment.
        let rows = self.evaluate_inner(plan, 0, &mut HashMap::new())?;
        Ok(Rc::unwrap_or_clone(rows))
    }

    fn evaluate_inner(
        &self,
        plan: &Plan,
        depth: usize,
        memo: &mut HashMap<*const Operation, Rc<Rows>>,
    ) -> Result<Rc<Rows>, Fault> {
        if depth >= 96 {
            return Err(Fault::new("P001", "pattern composition depth exceeded"));
        }
        let id = Rc::as_ptr(&plan.op);
        if let Some(rows) = memo.get(&id) {
            return Ok(rows.clone());
        }
        let mut inner = |plan: &Plan| self.evaluate_inner(plan, depth + 1, memo);
        let rows = match plan.op.as_ref() {
            Operation::Leaf {
                pattern,
                site,
                contracts,
            } => self.leaf(pattern, site, contracts)?,
            Operation::Project(input, slots) => inner(input)?.hide(slots),
            Operation::Combine(op, left, right) => {
                let l = inner(left)?;
                let r = inner(right)?;
                l.combine_with(*op, &r, &right.label, Some(&self.complete))
                    .map_err(|e| Fault::new("P001", e))?
            }
            Operation::AtLeast {
                input,
                required,
                by,
                distinct,
            } => inner(input)?.group(*required, by, *distinct),
        };
        let rows = Rc::new(rows);
        if depth > 0 && Rc::strong_count(&plan.op) > 1 {
            memo.insert(id, rows.clone());
        }
        Ok(rows)
    }

    fn leaf(&self, pattern: &Pattern, site: &str, contracts: &[Contract]) -> Result<Rows, Fault> {
        let mut rows = Rows::new(pattern.names().map(String::from).collect());
        for atom in pattern.atoms() {
            let p = &atom.predicate.value;
            rows.predicates.insert(p.clone());
            if self.profile == Regime::Subclass && p.as_str() == rdf::TYPE.as_str() {
                rows.predicates
                    .insert(Arc::new(rdfs::SUB_CLASS_OF.into_owned()));
            }
        }
        let graph = &self.graph;
        let conditions = Condition::compile(pattern, &graph.terms);

        let mut count = 0;
        let mut failure = None;
        visit_while(graph, pattern, &conditions, None, |env| {
            count += 1;
            if count > MAX_PROOF_STEPS {
                return false;
            }
            let value = |slot: usize| graph.terms.value(env[slot].unwrap()).clone();
            let key: Vec<_> = pattern
                .columns()
                .iter()
                .map(|c| value(c.slot.value))
                .collect();
            let mut unproven = Vec::new();
            let mut checks = Vec::new();
            for hint in contracts {
                let subject = value(hint.slot);
                let variable = &pattern.variables()[hint.slot];
                let check = match hint.ty.check(
                    Some(self),
                    Some(&subject),
                    "RDF term",
                    variable,
                    hint.site.clone(),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        failure = Some(e);
                        return false;
                    }
                };
                if check.status != Status::Established {
                    unproven.push(Obligation {
                        variable: variable.clone(),
                        value: subject,
                        class: check.expected.clone(),
                        site: check.site.clone(),
                        status: check.status,
                        reason: check.reason.clone(),
                    })
                }
                checks.push(check);
            }
            let terms = pattern
                .variables()
                .iter()
                .enumerate()
                .map(|(i, name)| (name.clone(), value(i)))
                .collect();
            let derivations: Vec<_> = conditions
                .iter()
                .map(|c| self.trace(vec![fact_id(graph, &c.ground(env)).unwrap()]))
                .collect();
            let paths = derivations.iter().map(Trace::assertions).collect();
            rows.keys
                .entry(key)
                .or_default()
                .push(vec![Rc::new(Step::Body {
                    site: site.into(),
                    snapshot: self.identity.clone(),
                    terms,
                    paths,
                    derivations,
                    checks,
                    unproven,
                })]);
            true
        });
        if let Some(e) = failure {
            return Err(e);
        }
        if count > MAX_PROOF_STEPS {
            Err(Fault::new("P001", PROOF_LIMIT))
        } else {
            Ok(rows)
        }
    }
}
