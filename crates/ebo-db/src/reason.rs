//! What the database derives: the settings it keeps, and the rules of
//! `rules.ebo` as `reason.ebo` reads them.
use crate::{R, data, plan::record};
use ebo_runtime::{
    program::Value,
    reason::{Regime, RuleTerm, rule_clauses},
};
use oxrdf::{NamedNode, Term};
use serde::{Deserialize, Serialize};

/// The predicates of derived quads that rules see and queries do not.
pub const HELPERS: [&str; 6] = [
    "urn:ebo:logic:under",
    "urn:ebo:logic:has",
    "urn:ebo:logic:apart",
    "urn:ebo:logic:and",
    "urn:ebo:logic:all",
    REP,
];
/// The predicate of the facts that put a term in a group of equal ones.
pub const REP: &str = "urn:ebo:logic:rep";
pub const SAME: &str = "http://www.w3.org/2002/07/owl#sameAs";

/// The most facts that one change may derive, unless the database says.
pub const LIMIT: u64 = 100_000_000;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub profile: String,
    /// The graphs that every other graph reasons with: IRIs, or `default`.
    pub shared: Vec<String>,
    /// A digest of the rules that the stored facts were derived by.
    pub rules: String,
    pub limit: u64,
}
impl Config {
    pub fn new(profile: &str, mut shared: Vec<String>, limit: u64) -> R<Self> {
        for graph in shared.iter().filter(|g| *g != "default") {
            NamedNode::new(graph.as_str()).map_err(|e| format!("{graph}: {e}"))?;
        }
        shared.sort();
        shared.dedup();
        let mut config = Self {
            profile: profile.into(),
            shared,
            rules: String::new(),
            limit,
        };
        config.rules = config.digest()?;
        Ok(config)
    }
    pub fn regime(&self) -> R<Regime> {
        match self.profile.as_str() {
            "rdfs" => Ok(Regime::Rdfs),
            "owl-rl" => Ok(Regime::OwlRl),
            other => Err(format!("unknown profile {other}; there are rdfs and owl-rl").into()),
        }
    }
    /// A digest of the rules that this program derives by.
    pub fn digest(&self) -> R<String> {
        let rules = format!("{:?}", rule_clauses(self.regime()?));
        Ok(ebo_binary::digest(rules.as_bytes()))
    }
    /// The terms that the store must number for reasoning: the names in the
    /// rules and the shared graphs.
    pub fn names(&self) -> R<Vec<Term>> {
        let mut names = vec![];
        for rule in rule_clauses(self.regime()?) {
            for atom in rule.body.iter().chain([&rule.head]) {
                for part in atom {
                    if let RuleTerm::Name(name) = part {
                        names.push(name.clone());
                    }
                }
            }
        }
        for graph in self.shared.iter().filter(|g| *g != "default") {
            names.push(NamedNode::new(graph.as_str())?.into());
        }
        // Where a rule says that things are equal, groups of them are kept.
        if names.contains(&NamedNode::new(SAME)?.into()) {
            names.push(NamedNode::new(REP)?.into());
        }
        names.sort_by_cached_key(ToString::to_string);
        names.dedup();
        Ok(names)
    }
    /// The record that `reason` of reason.ebo takes. `find` gives the number
    /// of a term by its key.
    pub fn request(&self, full: bool, find: impl Fn(&str) -> R<i64>) -> R<Value> {
        let id = |term: &Term| find(&data::key(term)?);
        let atom = |atom: &[RuleTerm; 3]| -> R<Value> {
            let slots = atom.iter().map(|part| -> R<Value> {
                let (var, id) = match part {
                    RuleTerm::Var(v) => (i64::try_from(*v)?, 0),
                    RuleTerm::Name(n) => (-1, id(n)?),
                };
                Ok(record([
                    ("var", Value::Integer(var)),
                    ("id", Value::Integer(id)),
                ]))
            });
            Ok(Value::List(slots.collect::<R<Vec<_>>>()?.into()))
        };
        let mut rules = vec![];
        for rule in rule_clauses(self.regime()?) {
            let premises = rule.body.iter().map(atom).collect::<R<Vec<_>>>()?;
            rules.push(record([
                ("premises", Value::List(premises.into())),
                ("head", atom(&rule.head)?),
            ]));
        }
        let shared = self.shared.iter().map(|g| -> R<Value> {
            Ok(Value::Integer(match g.as_str() {
                "default" => data::NONE,
                g => id(&NamedNode::new(g)?.into())?,
            }))
        });
        let names = self.names()?;
        let number = |name: &str| -> R<i64> {
            let name: Term = NamedNode::new(name)?.into();
            if names.contains(&name) {
                id(&name)
            } else {
                Ok(-2)
            }
        };
        let same = number(SAME)?;
        let rep = number(REP)?;
        // The words of the rules, which stand for any group that holds them.
        let words = names
            .iter()
            .filter(|n| matches!(n, Term::NamedNode(_)))
            .map(|n| Ok(Value::Integer(id(n)?)))
            .collect::<R<Vec<_>>>()?;
        let mut helping = vec![];
        for name in HELPERS {
            let name: Term = NamedNode::new(name)?.into();
            if names.contains(&name) {
                helping.push(Value::Integer(id(&name)?));
            }
        }
        Ok(record([
            ("same", Value::Integer(same)),
            ("rep", Value::Integer(rep)),
            ("names", Value::List(words.into())),
            ("helping", Value::List(helping.into())),
            ("rules", Value::List(rules.into())),
            ("shared", Value::List(shared.collect::<R<Vec<_>>>()?.into())),
            ("full", Value::Bool(full)),
            (
                "limit",
                Value::Integer(i64::try_from(self.limit).unwrap_or(i64::MAX)),
            ),
        ]))
    }
}
