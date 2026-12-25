//! Why a fact is in a graph. `lang/why.ebo` searches for the proof and
//! writes it; this reads the fact and answers what the program asks.
use crate::{
    R, data,
    engine::{Engine, Session, Version},
    reason::{Config, HELPERS, SAME},
    values::{list, record, text},
};
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value,
    reason::rule_clauses,
};
use oxrdf::{NamedNode, Term};
use oxrdfio::{RdfFormat, RdfParser};

type Row = [i64; 4];

fn row(row: &[i64]) -> Value {
    list(row.iter().map(|n| Value::Integer(*n)))
}

fn rows(value: &Value) -> R<Vec<Row>> {
    let number = |n: &Value| match n {
        Value::Integer(n) => R::Ok(*n),
        _ => Err("expected a number".into()),
    };
    let Value::List(facts) = value else {
        return Err("expected facts".into());
    };
    facts
        .iter()
        .map(|fact| match fact {
            Value::List(f) if f.len() == 4 => {
                let f = f.iter().map(number).collect::<R<Vec<_>>>()?;
                Ok([f[0], f[1], f[2], f[3]])
            }
            _ => Err("expected a fact".into()),
        })
        .collect()
}

struct Search<'a, 'b, 'c> {
    session: &'a mut Session<'b, 'c>,
    version: &'a Version,
    config: Option<&'a Config>,
    reader: data::Reader,
}

impl Search<'_, '_, '_> {
    fn run(&mut self, primitive: &str, value: &Value) -> R<Value> {
        let config = || self.config.ok_or("nothing is derived here");
        Ok(match primitive {
            "kinds" => {
                let kinds = self.session.kinds(self.version, &rows(value)?)?;
                list(kinds.into_iter().map(|(stated, derived)| {
                    list([Value::Bool(stated), Value::Bool(derived)].into_iter())
                }))
            }
            "originals" => {
                let found = self
                    .session
                    .originals(self.version, config()?, &rows(value)?)?;
                record([
                    ("same", list(found.same.into_iter().map(Value::Bool))),
                    (
                        "copies",
                        list(found.copies.into_iter().map(|(goal, fact, stated)| {
                            record([
                                ("goal", Value::Integer(goal as i64)),
                                ("fact", row(&fact)),
                                ("stated", Value::Bool(stated)),
                            ])
                        })),
                    ),
                ])
            }
            "ways" => {
                let ways = self.session.ways(self.version, config()?, &rows(value)?)?;
                list(ways.into_iter().map(|way| {
                    record([
                        ("rule", Value::Integer(way.rule as i64)),
                        ("within", Value::Integer(way.graph)),
                        ("head", row(&way.head)),
                        ("premises", list(way.premises.iter().map(|p| row(p)))),
                    ])
                }))
            }
            "names" => {
                let Value::List(ids) = value else {
                    return Err("expected numbers".into());
                };
                list(ids.iter().map(|id| {
                    match id {
                        Value::Integer(id) => text(
                            self.reader
                                .term(*id)
                                .map_or_else(|| format!("?{id}"), |t| t.to_string()),
                        ),
                        _ => text("?"),
                    }
                }))
            }
            _ => return Err(format!("unknown primitive {primitive}").into()),
        })
    }
}

impl Host for Search<'_, '_, '_> {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value, String> {
        self.run(primitive, &value).map_err(|e| e.to_string())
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
    let config = engine.reasoning();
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
    let names: Vec<&str> = match &config {
        Some(config) => rule_clauses(config.regime()?)
            .iter()
            .map(|r| r.name)
            .collect(),
        None => vec![],
    };
    let asked = version.clone();
    let found = engine.run(move |session| {
        let question = record([
            ("target", row(&target)),
            ("shared", row(&shared)),
            ("reasoning", Value::Bool(config.is_some())),
            ("none", Value::Integer(data::NONE)),
            ("helping", row(&helping)),
            ("names", list(names.into_iter().map(crate::values::text))),
            ("same", crate::values::text(SAME)),
        ]);
        let mut search = Search {
            session,
            version: &asked,
            config: config.as_ref(),
            reader: asked.data.reader(),
        };
        let found = Tool::named("why").run("start", vec![question], &mut search)?;
        Ok(match found {
            Value::String(proof) => Some(proof.to_string()),
            _ => None,
        })
    })?;
    Ok(found.unwrap_or_else(|| absent.into()))
}
