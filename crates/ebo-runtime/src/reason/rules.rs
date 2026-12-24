//! The rule table of each profile, read from `rules.ebo`. Variables are local
//! to a rule. A missing head means a clash.
use super::{Graph, Regime, RuleClause, RuleTerm};
use crate::{
    graph::Id,
    logic::{Part, Template},
    program::{Value, offline_call},
    self_host::library,
};
use oxrdf::{Literal, NamedNode, Term, vocab::xsd};
use std::sync::{Arc, OnceLock};

const SOURCE: &str = include_str!("rules.ebo");
const CLASH: &str = "urn:ebo:logic:clash";

#[derive(Copy, Clone, Debug)]
pub(crate) enum Slot {
    Var(usize),
    Fixed(Id),
}
pub(crate) type Atom = [Slot; 3];

pub(crate) struct Rule {
    pub name: &'static str,
    pub body: Vec<Atom>,
    pub head: Option<Atom>,
}

/// A rule as written, before a graph numbers its names.
struct Written {
    name: &'static str,
    body: Vec<Template>,
    head: Option<Template>,
}

struct Profiles {
    subclass: Vec<Written>,
    rdfs: Vec<Written>,
    owl: Vec<Written>,
    /// The database's, which may have more premises than a proof keeps.
    database: Vec<Written>,
}

/// The file is part of the build, so it is read once and a fault in it is a
/// fault in Ebo.
fn written() -> &'static Profiles {
    static READ: OnceLock<Profiles> = OnceLock::new();
    READ.get_or_init(|| {
        let program = library("rules.ebo", SOURCE).expect("embedded rules link");
        let read = |export: &str| {
            let answer = offline_call(&program, export, vec![]);
            let Ok(Value::List(rules)) = answer else {
                panic!("embedded rules list {export}: {:?}", answer.err());
            };
            rules.iter().map(one).collect::<Vec<Written>>()
        };
        // The join keeps one slot per premise and six per variable.
        let proved = |export: &str| {
            let rules = read(export);
            for rule in &rules {
                assert!(rule.body.len() <= 4, "{} has too many premises", rule.name);
                let mut names = std::collections::BTreeSet::new();
                for part in rule.body.iter().flatten() {
                    if let Part::Var(v) = part {
                        names.insert(v.as_str());
                    }
                }
                assert!(names.len() <= 6, "{} has too many variables", rule.name);
            }
            rules
        };
        Profiles {
            subclass: proved("subclass"),
            rdfs: proved("rdfsClosure"),
            owl: proved("owlRL"),
            database: read("databaseOwl"),
        }
    })
}

fn one(rule: &Value) -> Written {
    let Value::Record(fields) = rule else {
        panic!("a rule is a record");
    };
    let (Some(Value::String(name)), Some(Value::Clause(clause))) =
        (fields.get("name"), fields.get("rule"))
    else {
        panic!("a rule has a name and a clause");
    };
    let clash = matches!(&clause.head()[1], Part::Name(p) if p.as_str() == CLASH);
    Written {
        name: name.to_string().leak(),
        body: clause.body().to_vec(),
        head: (!clash).then(|| clause.head().clone()),
    }
}

fn chosen(profile: Regime) -> &'static [Written] {
    let all = written();
    match profile {
        Regime::None => &[],
        Regime::Subclass => &all.subclass,
        Regime::Rdfs => &all.rdfs,
        Regime::OwlRl => &all.owl,
    }
}

/// The rules that the database derives by. A clash concludes which rule the
/// thing `?x` breaks.
pub(super) fn clauses(profile: Regime) -> Vec<RuleClause> {
    let rules = match profile {
        Regime::OwlRl => written().database.as_slice(),
        other => chosen(other),
    };
    rules
        .iter()
        .map(|rule| {
            let mut variables: Vec<&str> = Vec::new();
            let mut atom = |triple: &'static Template| {
                triple.each_ref().map(|part| match part {
                    Part::Name(n) => RuleTerm::Name(constant(n)),
                    Part::Var(v) => RuleTerm::Var(number(&mut variables, v)),
                })
            };
            let body: Vec<_> = rule.body.iter().map(&mut atom).collect();
            let head = rule.head.as_ref().map(&mut atom);
            let head = head.unwrap_or_else(|| {
                [
                    RuleTerm::Var(
                        variables
                            .iter()
                            .position(|v| v.trim_start_matches('?') == "x")
                            .expect("a clash names ?x"),
                    ),
                    RuleTerm::Name(NamedNode::new_unchecked(CLASH).into()),
                    RuleTerm::Name(Literal::new_simple_literal(rule.name).into()),
                ]
            });
            RuleClause {
                name: rule.name,
                body,
                head,
            }
        })
        .collect()
}

/// A name in a rule, or the number that it stands for.
fn constant(name: &NamedNode) -> Term {
    let number = |n: &str| Literal::new_typed_literal(n, xsd::NON_NEGATIVE_INTEGER).into();
    match name.as_str() {
        "urn:ebo:logic:zero" => number("0"),
        "urn:ebo:logic:one" => number("1"),
        _ => name.clone().into(),
    }
}

/// The number of a variable within its rule.
fn number<'a>(seen: &mut Vec<&'a str>, variable: &'a str) -> usize {
    seen.iter().position(|v| *v == variable).unwrap_or_else(|| {
        seen.push(variable);
        assert!(seen.len() <= 16, "too many variables");
        seen.len() - 1
    })
}

pub(crate) fn table(g: &mut Graph, profile: Regime) -> Vec<Rule> {
    let terms = Arc::make_mut(&mut g.terms);
    chosen(profile)
        .iter()
        .map(|rule| {
            let mut variables: Vec<&str> = Vec::new();
            let mut atom = |triple: &'static Template| {
                triple.each_ref().map(|part| match part {
                    Part::Name(n) => Slot::Fixed(terms.intern(NamedNode::clone(n))),
                    Part::Var(v) => Slot::Var(number(&mut variables, v)),
                })
            };
            Rule {
                name: rule.name,
                body: rule.body.iter().map(&mut atom).collect(),
                head: rule.head.as_ref().map(&mut atom),
            }
        })
        .collect()
}
