//! First-class RDF clauses over an explicitly selected, assertion-only graph.
//! Search and evidence formatting are outside the logical kernel.
mod discovery;
mod expand;
pub use discovery::{RuleDiscovery, RulePlan, RuleProof};
mod explain;
mod lineage;
mod reflect;
pub(crate) use explain::Explainer;
pub use explain::explain;
pub(crate) use lineage::is_stated;
pub use lineage::{
    Justification, ProofFact, Support, is_derived, lineage, report as lineage_report,
};
pub(crate) use reflect::Graph;
pub mod replay;
mod search;
use search::Closure;
pub use search::DEFAULT_BUDGET;

use crate::{
    algebra::{Operation, Plan},
    proof::Instruction,
    reason::Regime,
    view::{Data, View},
};
use ebo_core::{Ground, Iri, Port};
use ebo_kernel::{Atom, MAX_STEPS, Rule, Term, Theory};
use oxrdf::{Triple, TripleRef};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub type Result<T> = std::result::Result<T, String>;
pub type Row = [Iri; 3];
pub type Template = [Part; 3];
pub(crate) const MAX_BODY: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Part {
    Name(Iri),
    Var(String),
}
impl Part {
    pub fn text(&self) -> &str {
        match self {
            Self::Name(n) => n.as_str(),
            Self::Var(v) => v,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Clause {
    body: Vec<Template>,
    head: Template,
}

pub(crate) fn pattern(plan: &Plan) -> Result<Vec<Template>> {
    let Operation::Leaf {
        pattern, contracts, ..
    } = &*plan.op
    else {
        return Err("expected a single positive pattern".into());
    };
    if !contracts.is_empty() {
        return Err("rule bodies require explicit type atoms, not output hints".into());
    }
    let port = |p: &Port| match p {
        Port::Slot(i) => Ok(Part::Var(pattern.variables()[*i].clone())),
        Port::Constant(Ground::Iri(i)) => Ok(Part::Name(i.clone())),
        _ => Err("rule patterns support named IRIs only".to_string()),
    };
    pattern
        .atoms()
        .iter()
        .map(|a| {
            Ok([
                port(&a.subject.value)?,
                Part::Name(a.predicate.value.clone()),
                port(&a.object.value)?,
            ])
        })
        .collect()
}

impl Clause {
    pub fn new(body: Vec<Template>, head: Template) -> Result<Self> {
        if body.is_empty() || body.len() > MAX_BODY {
            return Err(format!("a rule requires 1..={MAX_BODY} premises"));
        }
        let vars: BTreeSet<_> = body
            .iter()
            .flatten()
            .filter(|t| matches!(t, Part::Var(_)))
            .collect();
        for term in &head {
            if matches!(term, Part::Var(_)) && !vars.contains(term) {
                return Err(format!("unbound head variable {}", term.text()));
            }
        }
        if vars
            .iter()
            .any(|v| !v.text().starts_with('?') || v.text().len() < 2)
        {
            return Err("invalid variable name".into());
        }
        Ok(Self { body, head })
    }
    pub fn from_pattern(plan: &Plan, head: Template) -> Result<Self> {
        for term in &head {
            if let Part::Var(name) = term
                && !plan.columns.contains(name)
            {
                return Err(format!("the head cannot capture private variable {name}"));
            }
        }
        Self::new(pattern(plan)?, head)
    }
    pub fn body(&self) -> &[Template] {
        &self.body
    }
    pub fn head(&self) -> &Template {
        &self.head
    }
    pub fn report(&self) -> Json {
        json!({"kind":"clause","body":self.body.iter().map(|t|t.each_ref().map(Part::text)).collect::<Vec<_>>(),
               "head":self.head.each_ref().map(Part::text)})
    }
}

/// A value records a proposed policy. Only a caller explicitly choosing this
/// value as its theory authorizes these rules for a particular derivation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy(Vec<Clause>);
impl Policy {
    pub fn new(clauses: Vec<Clause>) -> Result<Self> {
        if clauses.len() > 1024 {
            return Err("at most 1024 rules per theory".into());
        }
        if clauses.iter().collect::<BTreeSet<_>>().len() != clauses.len() {
            return Err("duplicate clause in theory".into());
        }
        Ok(Self(clauses))
    }
    pub fn rules(&self) -> &[Clause] {
        &self.0
    }
    pub fn report(&self) -> Json {
        json!({"kind":"theory","rules":self.0.iter().map(Clause::report).collect::<Vec<_>>()})
    }
}

/// Use one interning table per claim. Slot numbers are local to one clause.
#[derive(Default, Clone)]
struct Symbols {
    names: Vec<Iri>,
    ids: BTreeMap<Iri, u32>,
}
impl Symbols {
    fn intern(&mut self, n: &Iri) -> Term {
        let i = self.ids.entry(n.clone()).or_insert_with(|| {
            let i = self.names.len() as u32;
            self.names.push(n.clone());
            i
        });
        Term::Constant(*i)
    }
    fn row(&mut self, row: &Row) -> Atom {
        Atom {
            relation: 0,
            terms: row.iter().map(|n| self.intern(n)).collect(),
        }
    }
    fn clause(&mut self, c: &Clause) -> Rule {
        let mut vars = BTreeMap::new();
        let mut atom = |triple: &Template| Atom {
            relation: 0,
            terms: triple
                .iter()
                .map(|p| match p {
                    Part::Name(n) => self.intern(n),
                    Part::Var(name) => {
                        let next = vars.len() as u16;
                        Term::Slot(*vars.entry(name.clone()).or_insert(next))
                    }
                })
                .collect(),
        };
        Rule {
            body: c.body.iter().map(&mut atom).collect(),
            head: atom(&c.head),
        }
    }
    fn rules(&mut self, t: &Policy) -> Vec<Rule> {
        t.0.iter().map(|c| self.clause(c)).collect()
    }
    fn decode(&self, fact: &Atom) -> Row {
        std::array::from_fn(|i| {
            let Term::Constant(id) = fact.terms[i] else {
                unreachable!("checked ground facts")
            };
            self.names[id as usize].clone()
        })
    }
}

fn assertions(view: &View) -> Result<Vec<Row>> {
    if view.profile != Regime::None || view.is_canonical() {
        return Err("rules require a raw snapshot with inference off".into());
    }
    if view.facts().len() > MAX_STEPS {
        return Err("too many source facts".into());
    }
    view.facts()
        .map(|f| {
            let [Ground::Iri(s), Ground::Iri(p), Ground::Iri(o)] = &f.triple else {
                return Err("rule inference requires IRI triples".into());
            };
            Ok([s.clone(), p.clone(), o.clone()])
        })
        .collect()
}

pub struct Derivation {
    view: Rc<View>,
    policy: Rc<Policy>,
    symbols: Symbols,
    result: Closure,
    shortcuts: usize,
}

impl Derivation {
    pub fn run(view: Rc<View>, policy: Rc<Policy>, mut budget: usize) -> Result<Self> {
        let rows = assertions(&view)?;
        let mut symbols = Symbols::default();
        let given: Vec<_> = rows.iter().map(|r| symbols.row(r)).collect();
        let rules = symbols.rules(&policy);
        let result = Closure::run(given.clone(), &rules, &mut budget)?;
        result.check(&rules, &given)?;
        Ok(Self {
            view,
            policy,
            symbols,
            result,
            shortcuts: 0,
        })
    }
    pub fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        self.result.facts.iter().map(|f| self.symbols.decode(f))
    }
    /// One base firing per derived row, in the same order as rows().
    /// The original rules suffice even when the producer used shortcuts.
    pub(crate) fn firings(&self) -> impl Iterator<Item = Option<(usize, &[usize])>> {
        self.result
            .supports
            .iter()
            .map(|choices| choices.first().map(|f| (f.rule, f.inputs.as_slice())))
    }
    /// New facts produced by one synchronous application of the chosen plan,
    /// excluding inputs. This measures logical depth, not physical work.
    pub fn first_round(&self) -> impl Iterator<Item = Row> + '_ {
        self.result
            .first_round
            .iter()
            .map(|f| self.symbols.decode(f))
    }
    /// Find a triple among the facts of this closure.
    pub(crate) fn justify(self: &Rc<Self>, t: TripleRef) -> Option<Justification> {
        let (oxrdf::NamedOrBlankNodeRef::NamedNode(s), oxrdf::TermRef::NamedNode(o)) =
            (t.subject, t.object)
        else {
            return None;
        };
        let id = self.position([s, t.predicate, o].map(|n| Iri::new(n.into_owned())))?;
        Some(Justification {
            run: self.clone(),
            id,
        })
    }
    fn position(&self, row: Row) -> Option<usize> {
        let terms = row
            .iter()
            .map(|n| self.symbols.ids.get(n).copied().map(Term::Constant))
            .collect::<Option<Vec<_>>>()?;
        self.result.ids.get(&Atom { relation: 0, terms }).copied()
    }
    pub fn graph(self: &Rc<Self>) -> Data {
        Data::concluded(
            format!("conclusions({})", self.view.identity()),
            ebo_data::Dataset::from_triples(
                self.rows()
                    .map(|[s, p, o]| Triple::new((*s).clone(), (*p).clone(), (*o).clone())),
            ),
            self.clone(),
        )
    }
    pub(crate) fn data(&self) -> &Rc<Data> {
        &self.view.data
    }
    pub fn report(&self) -> Json {
        json!({"kind":"derivation","snapshot":self.view.identity(),"given":self.result.given,
               "firstRoundFacts":self.result.first_round.len(),"shortcutFirings":self.shortcuts,"facts":self.result.facts.len(),"rounds":self.result.rounds,"probes":self.result.probes,
               "supports":self.result.supports.iter().map(Vec::len).sum::<usize>()})
    }
    pub fn evidence(self: &Rc<Self>, goal: Row) -> Evidence {
        let id = self.position(goal.clone());
        Evidence {
            owner: self.clone(),
            id,
            goal,
        }
    }
}

pub struct Evidence {
    owner: Rc<Derivation>,
    id: Option<usize>,
    goal: Row,
}
impl Evidence {
    pub fn verify(&self, view: &View, policy: &Policy, expected: &Row) -> bool {
        if &self.goal != expected {
            return false;
        }
        let Some(id) = self.id else { return false };
        if !std::ptr::eq(view, self.owner.view.as_ref()) || policy != self.owner.policy.as_ref() {
            return false;
        }
        let Ok(source) = assertions(view) else {
            return false;
        };
        let mut symbols = Symbols::default();
        let facts: Vec<_> = source.iter().map(|r| symbols.row(r)).collect();
        let rules = symbols.rules(policy);
        let Ok(theory) = Theory::new(&rules) else {
            return false;
        };
        let goal = symbols.row(&self.goal);
        let result = &self.owner.result;
        result.check(&rules, &facts).is_ok()
            && theory.check(&facts, &goal, &result.program(id)).is_ok()
    }
    pub fn report(&self) -> Json {
        let run = &self.owner;
        let result = &run.result;
        let mut report = json!({"kind":"evidence","status":"unknown","goal":self.goal.each_ref().map(|n|n.as_str()),"snapshot":run.view.identity()});
        if let Some(id) = self.id {
            report["status"] = json!("proved");
            report["root"] = json!(id);
            report["proof"] = json!(
                result
                    .program(id)
                    .iter()
                    .map(Instruction::from)
                    .collect::<Vec<_>>()
            );
            report["nodes"]=Json::Array(result.ancestors(id,true).into_iter().map(|i|{
                let row=run.symbols.decode(&result.facts[i]);
                let mut item=json!({"id":i,"triple":row.each_ref().map(|n|n.as_str()),
                    "supports":result.supports[i].iter().map(|f|json!({"rule":f.rule,"inputs":f.inputs})).collect::<Vec<_>>()});
                if let Some(a) = run.assertion(i) {
                    item["origins"] = a.origins.iter().map(|o| lineage::origin(o)).collect();
                    if is_derived(a) {
                        item["lineage"] = lineage_report(a);
                    }
                }
                item
            }).collect());
        }
        report
    }
}
