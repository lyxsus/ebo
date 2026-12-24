//! Why a fact is in a graph. No proofs are stored: the rules run backwards from
//! the fact until every branch ends in stated facts.
use crate::{
    R, data,
    engine::{Engine, Session, Version, Way},
    reason::{Config, HELPERS},
};
use ebo_runtime::reason::rule_clauses;
use oxrdf::{NamedNode, Term};
use oxrdfio::{RdfFormat, RdfParser};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

type Row = [i64; 4];
/// How many derived facts a search looks into.
const GOALS: usize = 100_000;

/// What gives a derived fact: a rule, and the copy of each premise it used.
struct Proof {
    rule: usize,
    premises: Vec<Row>,
}

/// A search for the proof of one fact.
struct Search {
    shared: Vec<i64>,
    /// Copies of facts that are stated.
    stated: HashSet<Row>,
    /// The ways that each derived fact was concluded, in the order asked.
    ways: Vec<(Row, Way)>,
    proofs: HashMap<Row, Proof>,
}
impl Search {
    fn holds(&self, fact: Row) -> bool {
        self.stated.contains(&fact) || self.proofs.contains_key(&fact)
    }
    /// The graphs that a premise of a conclusion in `graph` may be in, that one
    /// first.
    fn graphs(&self, graph: i64) -> impl Iterator<Item = i64> {
        let own = (!self.shared.contains(&graph)).then_some(graph);
        own.into_iter().chain(self.shared.iter().copied())
    }
    /// Prove what the facts that hold so far allow. A fact is proved from
    /// facts that held before it, so no proof goes in a circle.
    fn settle(&mut self) {
        let mut more = true;
        while more {
            more = false;
            for (goal, way) in &self.ways {
                if self.holds(*goal) {
                    continue;
                }
                let copies: Option<Vec<Row>> = way
                    .premises
                    .iter()
                    .map(|[s, p, o]| {
                        self.graphs(goal[3])
                            .map(|g| [*s, *p, *o, g])
                            .find(|fact| self.holds(*fact))
                    })
                    .collect();
                let Some(premises) = copies else { continue };
                // A graph that is not shared concludes with a fact of its own.
                if !self.shared.contains(&goal[3]) && premises.iter().all(|p| p[3] != goal[3]) {
                    continue;
                }
                let proof = Proof {
                    rule: way.rule,
                    premises,
                };
                self.proofs.insert(*goal, proof);
                more = true;
            }
        }
    }
    /// Ask for the ways of more and more facts, the nearest first, until the
    /// target is proved or there is nothing left to ask.
    fn run(
        &mut self,
        session: &mut Session,
        version: &Version,
        config: &Config,
        target: Row,
    ) -> R<bool> {
        let mut asked = HashSet::from([target]);
        let mut frontier = vec![target];
        while !frontier.is_empty() {
            let ways = session.ways(version, config, &frontier)?;
            let mut copies = HashSet::new();
            for way in ways {
                let [s, p, o] = way.head;
                let goal = [s, p, o, way.graph];
                for [s, p, o] in &way.premises {
                    copies.extend(self.graphs(way.graph).map(|g| [*s, *p, *o, g]));
                }
                self.ways.push((goal, way));
            }
            let mut copies: Vec<Row> = copies.into_iter().collect();
            copies.sort_unstable();
            let kinds = session.kinds(version, &copies)?;
            frontier = vec![];
            for (fact, (stated, derived)) in copies.into_iter().zip(kinds) {
                if stated {
                    self.stated.insert(fact);
                } else if derived && asked.insert(fact) {
                    frontier.push(fact);
                }
            }
            if asked.len() > GOALS {
                return Err("the proof is too large to search".into());
            }
            self.settle();
            if self.proofs.contains_key(&target) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Lines that name terms.
struct Printer<'a> {
    search: &'a Search,
    reader: data::Reader,
    names: Vec<&'static str>,
    helping: Vec<i64>,
    shown: HashSet<Row>,
    out: String,
}
impl Printer<'_> {
    fn term(&self, id: i64) -> String {
        self.reader
            .term(id)
            .map_or_else(|| format!("?{id}"), |t| t.to_string())
    }
    /// The premises of a proof as a reader sees them: what a list holds is
    /// replaced by the facts that say so.
    fn visible(&self, premises: &[Row], into: &mut Vec<Row>) {
        for premise in premises {
            match self.search.proofs.get(premise) {
                Some(proof) if self.helping.contains(&premise[1]) => {
                    self.visible(&proof.premises, into);
                }
                _ if !into.contains(premise) => into.push(*premise),
                _ => {}
            }
        }
    }
    fn fact(&mut self, fact: Row, depth: usize) -> R<()> {
        let graph = match fact[3] {
            data::NONE => "the default graph".to_owned(),
            g => self.term(g),
        };
        let line = format!(
            "{}{} {} {}",
            "  ".repeat(depth),
            self.term(fact[0]),
            self.term(fact[1]),
            self.term(fact[2])
        );
        let search = self.search;
        match search.proofs.get(&fact) {
            None => writeln!(self.out, "{line}    stated in {graph}")?,
            Some(_) if !self.shown.insert(fact) => {
                writeln!(self.out, "{line}    in {graph}, as above")?;
            }
            Some(proof) => {
                let rule = self.names[proof.rule];
                writeln!(self.out, "{line}    in {graph}, by {rule}")?;
                let mut premises = vec![];
                self.visible(&proof.premises, &mut premises);
                for premise in premises {
                    self.fact(premise, depth + 1)?;
                }
            }
        }
        Ok(())
    }
}

/// The subject, predicate and object that a line of Turtle names.
fn triple(text: &str) -> R<[Term; 3]> {
    let line = format!("{} .", text.trim().trim_end_matches(" ."));
    let mut quads = RdfParser::from_format(RdfFormat::Turtle).for_slice(line.as_bytes());
    let quad = quads
        .next()
        .ok_or("name a subject, predicate and object")??;
    if quads.next().is_some() {
        return Err("name one fact".into());
    }
    Ok([quad.subject.into(), quad.predicate.into(), quad.object])
}

/// The proof of a fact of a graph, as indented lines.
pub fn explain(engine: &Engine, graph: Option<&str>, text: &str) -> R<String> {
    let version = engine.version();
    let config = engine.reasoning.clone();
    let graph = graph
        .filter(|g| *g != "default")
        .map(|g| NamedNode::new(g).map(Term::from))
        .transpose()?;
    let [s, p, o] = triple(text)?;
    let texts = &version.data.texts;
    let number = |term: &Term| -> R<Option<i64>> {
        let key = data::key(term)?;
        Ok(match data::inline_key(&key) {
            Some(id) => Some(id),
            None => texts.find(&key)?.map(|id| id as i64),
        })
    };
    let graph = match &graph {
        Some(g) => number(g)?,
        None => Some(data::NONE),
    };
    let absent = "the graph does not have this fact\n";
    let (Some(s), Some(p), Some(o), Some(g)) = (number(&s)?, number(&p)?, number(&o)?, graph)
    else {
        return Ok(absent.into());
    };
    let target = [s, p, o, g];
    let shared = match &config {
        Some(config) => config
            .shared
            .iter()
            .filter_map(|g| match g.as_str() {
                "default" => Some(Ok(data::NONE)),
                g => NamedNode::new(g)
                    .map_err(Into::into)
                    .and_then(|g| number(&g.into()))
                    .transpose(),
            })
            .collect::<R<Vec<_>>>()?,
        None => vec![],
    };
    let mut helping = vec![];
    for name in HELPERS {
        helping.extend(number(&NamedNode::new(name)?.into())?);
    }
    let asked = version.clone();
    let (search, found) = engine.run(move |session| {
        let mut search = Search {
            shared,
            stated: HashSet::new(),
            ways: vec![],
            proofs: HashMap::new(),
        };
        let (stated, derived) = session.kinds(&asked, &[target])?[0];
        let found = if stated {
            search.stated.insert(target);
            true
        } else if let (true, Some(config)) = (derived, &config) {
            if !search.run(session, &asked, config, target)? {
                return Err("this fact is derived, but no proof of it was found".into());
            }
            true
        } else {
            false
        };
        Ok((search, found))
    })?;
    if !found {
        return Ok(absent.into());
    }
    let names = match &engine.reasoning {
        Some(config) => rule_clauses(config.regime()?)
            .iter()
            .map(|r| r.name)
            .collect(),
        None => vec![],
    };
    let mut printer = Printer {
        search: &search,
        reader: version.data.reader(),
        names,
        helping,
        shown: HashSet::new(),
        out: String::new(),
    };
    printer.fact(target, 0)?;
    Ok(printer.out)
}
