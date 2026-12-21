//! A graph view is built once per snapshot and shared by all pattern leaves.
use crate::{
    Condition, Graph, Paths,
    algebra::{Assertion, Obligation, Operation, Plan, Rows, Step},
    algebra::{MAX_PROOF_STEPS, PROOF_LIMIT},
    join::visit_while,
};
use oxrdf::{
    BlankNode, GraphName, NamedOrBlankNode, Term, Triple,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use rdfx_core::{Iri, Pattern, Profile};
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
    events: Rc<HashMap<Triple, Vec<usize>>>,
}

impl Data {
    pub fn new(source: String, dataset: Dataset) -> Self {
        Self {
            source,
            dataset,
            events: Rc::default(),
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
        })
    }

    pub fn difference(&self, other: &Data) -> Result<Self, String> {
        let dataset = self
            .dataset
            .default_difference(&other.dataset)
            .ok_or("graph subtraction requires two single default graphs")?;
        Ok(Self {
            source: format!("({} - {})", self.source, other.source),
            dataset,
            events: self.events.clone(),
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
    pub profile: Profile,
    pub name: GraphName,
    pub complete: BTreeSet<Iri>,
    graph: Graph,
    identity: Rc<str>,
    assertions: Vec<Rc<Assertion>>,
}

impl View {
    pub fn new(
        data: Rc<Data>,
        profile: Profile,
        name: GraphName,
        complete: BTreeSet<Iri>,
    ) -> Result<Self, String> {
        let selected = data
            .dataset
            .graph(&name)
            .ok_or_else(|| format!("missing graph {name} in {}", data.source))?;
        let mut graph = Graph::empty();
        let mut assertions = Vec::with_capacity(selected.triples().len());
        for t in selected.triples() {
            graph.add(t.clone());
            let triple =
                graph.occurrences[assertions.len()].map(|id| graph.terms.value(id).clone());
            assertions.push(Rc::new(Assertion {
                triple,
                events: data.events.get(t).cloned().unwrap_or_default(),
                ranges: selected.origins(t).to_vec(),
            }));
        }
        if profile == Profile::Subclass {
            Paths::all_classes(&mut graph);
        }
        let identity = format!("{} {name} {profile:?}", data.source).into();
        Ok(Self {
            data,
            profile,
            name,
            complete,
            graph,
            identity,
            assertions,
        })
    }

    pub fn evaluate(&self, plan: &Plan) -> Result<Rows, String> {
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
    ) -> Result<Rc<Rows>, String> {
        if depth >= 96 {
            return Err("pattern composition depth exceeded".into());
        }
        let id = Rc::as_ptr(&plan.op);
        if let Some(rows) = memo.get(&id) {
            return Ok(rows.clone());
        }
        let mut inner = |plan: &Plan| self.evaluate_inner(plan, depth + 1, memo);
        let rows = match plan.op.as_ref() {
            Operation::Leaf { pattern, site } => self.leaf(pattern, site)?,
            Operation::Project(input, slots) => inner(input)?.hide(slots),
            Operation::Combine(op, left, right) => {
                let l = inner(left)?;
                let r = inner(right)?;
                l.combine_with(*op, &r, &right.label, Some(&self.complete))?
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

    fn leaf(&self, pattern: &Pattern, site: &str) -> Result<Rows, String> {
        let mut rows = Rows::new(pattern.names().map(String::from).collect());
        for atom in pattern.atoms() {
            let p = &atom.predicate.value;
            rows.predicates.insert(p.clone());
            if self.profile == Profile::Subclass && p.as_str() == rdf::TYPE.as_str() {
                rows.predicates
                    .insert(Arc::new(rdfs::SUB_CLASS_OF.into_owned()));
            }
        }
        let graph = &self.graph;
        let conditions = Condition::compile(pattern, &graph.terms);
        let paths = Paths::default();
        let mut count = 0;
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
            let unproven = pattern
                .columns()
                .iter()
                .filter_map(|c| {
                    let hint = c.hint.as_ref()?;
                    let slot = c.slot.value;
                    let subject = env[slot].unwrap();
                    if graph.terms.id(&hint.value).is_some_and(|id| {
                        graph
                            .index
                            .support(&[subject, graph.rdf_type, id])
                            .is_some()
                    }) {
                        return None;
                    }
                    Some(Obligation {
                        variable: pattern.variables()[slot].clone(),
                        value: value(slot),
                        class: hint.value.clone(),
                    })
                })
                .collect();
            let terms = pattern
                .variables()
                .iter()
                .enumerate()
                .map(|(i, name)| (name.clone(), value(i)))
                .collect();
            let paths = conditions
                .iter()
                .map(|c| {
                    paths
                        .path(graph, c.ground(env))
                        .into_iter()
                        .map(|i| self.assertions[i].clone())
                        .collect()
                })
                .collect();
            rows.keys
                .entry(key)
                .or_default()
                .push(vec![Rc::new(Step::Body {
                    site: site.into(),
                    snapshot: self.identity.clone(),
                    terms,
                    paths,
                    unproven,
                })]);
            true
        });
        if count > MAX_PROOF_STEPS {
            Err(PROOF_LIMIT.into())
        } else {
            Ok(rows)
        }
    }
}
