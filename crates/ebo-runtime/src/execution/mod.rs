//! Compile a finite observation of a resolved pattern, then execute only a
//! checked decision tree. The plan is inert and never carries read authority.
pub mod grant;
mod pool;
pub mod receipt;
pub use pool::{PoolPlan, PoolRun, Token};
mod session;
pub use session::{Access, Execution, Reply, Request, Session, Step};

use crate::{
    algebra::{Key, Plan, Reason},
    discovery::{Result, protocol, query},
    reason::Regime,
    view::{Data, View},
};
use ebo_data::Dataset;
use oxrdf::{GraphName, NamedOrBlankNodeRef, TermRef, Triple, TripleRef};
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Observe {
    #[default]
    Member,
    Witnesses,
    Decision,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(untagged)]
pub enum Answer {
    Member(bool),
    Witnesses(usize),
    Decision(String),
    Unknown { missing: Vec<String> },
}

#[derive(Clone, Debug)]
pub struct Options {
    pub observe: Observe,
    /// None follows every assertion supporting the chosen positive key.
    /// An explicit domain also admits absent assertions and anti-joins.
    pub varying: Option<Vec<Triple>>,
    pub rounds: usize,
    pub readable: Option<usize>,
    pub budget: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            observe: Observe::Member,
            varying: None,
            rounds: 2,
            readable: None,
            budget: 1_000_000,
        }
    }
}

pub struct QueryPlan {
    id: String,
    query: Plan,
    key: Key,
    observe: Observe,
    name: GraphName,
    coverage: Json,
    profile: Regime,
    fixed: HashSet<Triple>,
    axes: Vec<Triple>,
    classes: Vec<Answer>,
    table: Vec<usize>,
    rounds: usize,
    tree: Option<protocol::Tree<usize>>,
    report: Json,
}

fn observe(view: &View, query: &Plan, key: &Key, kind: Observe) -> Result<Answer> {
    let rows = view.evaluate(query).map_err(|e| e.to_string())?;
    if !rows.unproven().is_empty() {
        return Err("query has unproven type obligations".into());
    }
    let reason = rows.reason(key);
    if let Some(Reason::Incomplete { missing, .. }) = reason {
        return Ok(Answer::Unknown {
            missing: missing.iter().map(|i| i.as_str().to_owned()).collect(),
        });
    }
    Ok(match kind {
        Observe::Member => Answer::Member(reason.is_none()),
        Observe::Witnesses => {
            Answer::Witnesses(rows.keys.get(key).map_or(0, crate::algebra::Proofs::len))
        }
        Observe::Decision => Answer::Decision(match reason {
            None => "accepted".into(),
            Some(Reason::Missing) => "missing".into(),
            Some(Reason::Count {
                required,
                groups,
                column,
            }) => format!("count {column} {}/{required}", groups.len()),
            Some(Reason::Excluded { pattern, .. }) => format!("excluded by {pattern}"),
            Some(Reason::Incomplete { .. }) => unreachable!(),
        }),
    })
}

fn named(t: TripleRef) -> bool {
    matches!(t.subject, NamedOrBlankNodeRef::NamedNode(_))
        && matches!(t.object, TermRef::NamedNode(_))
}

fn terms(t: TripleRef) -> [String; 3] {
    [
        t.subject.to_string(),
        t.predicate.to_string(),
        t.object.to_string(),
    ]
}

fn sorted<'a>(triples: impl Iterator<Item = TripleRef<'a>>) -> Vec<[String; 3]> {
    let mut list: Vec<_> = triples.map(terms).collect();
    list.sort();
    list
}

pub(crate) fn digest(value: &impl Serialize) -> String {
    ebo_modules::content_id(&serde_json::to_vec(value).expect("finite Ebo record"))
}

/// A host-side snapshot stamp also commits to content. A source label is
/// insufficient for two branches of a local, user-supplied snapshot.
pub fn revision(view: &View) -> String {
    let graph = view.data.dataset.graph(&view.name).expect("selected graph");
    digest(&(
        view.identity(),
        view.profile.name(),
        view.name.to_string(),
        view.is_canonical(),
        view.coverage_key(),
        sorted(graph.triples()),
    ))
}

impl QueryPlan {
    pub fn compile(view: &View, query: &Plan, key: Key, options: Options) -> Result<Self> {
        if query.columns.len() != key.len() {
            return Err("selected key arity does not match pattern".into());
        }
        if view.is_canonical() {
            return Err("compileQuery requires an unprojected assertion view".into());
        }
        let graph = view
            .data
            .dataset
            .graph(&view.name)
            .ok_or("missing selected graph")?;
        if graph.triples().len() > 128 || !graph.triples().all(named) {
            return Err("compileQuery supports at most 128 named IRI triples".into());
        }
        let (axes, origins) = if let Some(axes) = options.varying {
            (axes, vec![])
        } else {
            let (axes, origins, _) = query::dependencies(view, query, &key)?;
            (axes, origins)
        };
        if !(1..=8).contains(&axes.len())
            || !axes.iter().all(|t| named(t.as_ref()))
            || axes.iter().collect::<HashSet<_>>().len() != axes.len()
        {
            return Err("expected 1..8 distinct variable IRI assertions".into());
        }
        let fixed: HashSet<_> = graph
            .triples()
            .map(TripleRef::into_owned)
            .filter(|t| !axes.contains(t))
            .collect();
        let worlds = 1usize << axes.len();
        let allowed = options.readable.unwrap_or(worlds - 1);
        if allowed >= worlds || !(1..=8).contains(&options.rounds) {
            return Err("invalid read mask or round bound (1..8)".into());
        }
        // Preserve source order for the fixed triples and axis order for
        // the variable set. The observations deliberately exclude provenance.
        let fixed_inputs: Vec<_> = graph
            .triples()
            .map(TripleRef::into_owned)
            .filter(|t| fixed.contains(t))
            .collect();
        let mut table = Vec::with_capacity(worlds);
        let mut classes = vec![];
        let mut labels = BTreeMap::new();
        for mask in 0..worlds {
            let varying = axes
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, t)| t);
            let triples = fixed_inputs.iter().chain(varying).cloned();
            let data = Data::new(format!("compile/{mask}"), Dataset::from_triples(triples));
            let trial = view
                .trial(data, false)
                .map_err(|e| format!("world {mask}: {e}"))?;
            let answer = observe(&trial, query, &key, options.observe)
                .map_err(|e| format!("world {mask}: {e}"))?;
            let label = *labels.entry(answer.clone()).or_insert_with(|| {
                classes.push(answer);
                classes.len() - 1
            });
            table.push(label);
        }
        let (policy, tree) = protocol::compile(&table, options.rounds, allowed, options.budget)?;
        let mut report = json!({
            "domain":"execution","status":policy["status"],"observe":options.observe,
            "columns":query.columns,"label":query.label,"key":key.iter().map(|x|x.text()).collect::<Vec<_>>(),
            "profile":view.profile.name(),"graph":view.name.to_string(),
            "complete":view.complete.iter().map(|i|i.as_str()).collect::<Vec<_>>(),
            "fixed":digest(&sorted(fixed.iter().map(Triple::as_ref))),"fixedCount":fixed.len(),
            "bits":axes.iter().map(|t| terms(t.as_ref())).collect::<Vec<_>>(),
            "worlds":worlds,"classes":classes,"table":table,"policy":policy,
            "authority":"none","scope":"selected observation only, no provenance or gradient substitution"
        });
        if view.paths_closed || !view.scoped.is_empty() {
            report["coverage"] = view.coverage();
        }
        let id = digest(&report);
        report["id"] = json!(id);
        report["origins"] = json!(origins);
        Ok(Self {
            id,
            query: query.clone(),
            key,
            observe: options.observe,
            name: view.name.clone(),
            coverage: view.coverage_key(),
            profile: view.profile,
            fixed,
            axes,
            classes,
            table,
            rounds: options.rounds,
            tree,
            report,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn report(&self) -> &Json {
        &self.report
    }
    pub fn rounds(&self) -> usize {
        self.rounds
    }
    pub fn axes(&self) -> &[Triple] {
        &self.axes
    }
    pub fn table(&self) -> &[usize] {
        &self.table
    }
    pub fn classes(&self) -> &[Answer] {
        &self.classes
    }
    pub fn observation(&self) -> Observe {
        self.observe
    }
    pub fn reference(&self, view: &View) -> Result<Answer> {
        observe(view, &self.query, &self.key, self.observe)
    }

    /// A trusted host checks the fixed part at admission. This linear
    /// snapshot check is separate from the count of adaptive bit requests.
    pub fn check_scope(&self, view: &View) -> Result<()> {
        if view.name != self.name
            || view.profile != self.profile
            || view.is_canonical()
            || view.coverage_key() != self.coverage
        {
            return Err("graph, inference or completeness changed".into());
        }
        let graph = view.data.dataset.graph(&view.name).ok_or("missing graph")?;
        let mut count = 0;
        for triple in graph.triples().map(TripleRef::into_owned) {
            if !self.axes.contains(&triple) {
                if !self.fixed.contains(&triple) {
                    return Err("fixed assertions changed".into());
                }
                count += 1;
            }
        }
        if count != self.fixed.len() {
            return Err("fixed assertions changed".into());
        }
        Ok(())
    }

    pub(crate) fn project(&self, view: &View, mask: usize) -> usize {
        let graph = view.data.dataset.graph(&view.name).expect("selected graph");
        self.axes.iter().enumerate().fold(0, |bits, (i, t)| {
            if mask & (1 << i) != 0 && graph.contains(t) {
                bits | (1 << i)
            } else {
                bits
            }
        })
    }

    /// Materialize a counterfactual over a checked default-graph input.
    /// Used by the debugger and conformance tests, never by the fast path.
    pub fn counterfactual(&self, view: &View, world: usize) -> Result<View> {
        self.check_scope(view)?;
        if self.name != GraphName::DefaultGraph || world >= self.table.len() {
            return Err("counterfactual needs a default graph and in-range mask".into());
        }
        let fixed = view
            .data
            .dataset
            .default_graph()
            .triples()
            .map(TripleRef::into_owned)
            .filter(|t| self.fixed.contains(t));
        let varying = self
            .axes
            .iter()
            .enumerate()
            .filter(|(i, _)| world & (1 << i) != 0)
            .map(|(_, t)| t.clone());
        let data = Data::new(
            format!("trial/{world}"),
            Dataset::from_triples(fixed.chain(varying)),
        );
        view.trial(data, false).map_err(|e| e.to_string())
    }

    pub fn world(&self, view: &View) -> Result<usize> {
        self.check_scope(view)?;
        Ok(self.project(view, self.table.len() - 1))
    }

    pub(crate) fn node(
        &self,
        known: usize,
        bits: usize,
        left: usize,
    ) -> Result<(usize, Option<usize>)> {
        self.tree
            .as_ref()
            .ok_or("plan has no verified policy")?
            .node(known, bits, left)
    }
}
