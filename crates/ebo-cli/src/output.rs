use crate::system::values::{list, record, text};
use ebo_core::{Iri, Profile, Request};
use ebo_runtime::{Observation, Witness, lang::write, program::Value};
use serde::Serialize;
use std::{collections::BTreeMap, io};

#[derive(Serialize)]
struct Answer<'a> {
    columns: Vec<&'a str>,
    keys: Vec<Vec<&'a str>>,
    selected: Vec<&'a str>,
    witnesses: Vec<Explanation<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unproven: Vec<Obligation<'a>>,
}

#[derive(Serialize)]
struct Explanation<'a> {
    terms: BTreeMap<&'a str, &'a str>,
    paths: Vec<Vec<[&'a str; 3]>>,
}

#[derive(Serialize)]
struct Obligation<'a> {
    key: Vec<&'a str>,
    variable: &'a str,
    class: &'a str,
}

fn strings(key: &[Iri]) -> Vec<&str> {
    key.iter().map(|term| term.as_str()).collect()
}

pub fn json(out: &mut impl io::Write, result: &Observation, proofs: &[Witness]) -> io::Result<()> {
    let request = result.request();
    let pattern = request.pattern();
    let answer = Answer {
        columns: pattern.names().collect(),
        keys: result.keys().iter().map(|key| strings(key)).collect(),
        selected: strings(request.selected()),
        witnesses: proofs
            .iter()
            .map(|proof| Explanation {
                terms: pattern
                    .variables()
                    .iter()
                    .map(String::as_str)
                    .zip(strings(&proof.values))
                    .collect(),
                paths: proof
                    .paths
                    .iter()
                    .map(|path| {
                        path.iter()
                            .map(|&i| result.occurrence(i).unwrap().map(|iri| iri.as_str()))
                            .collect()
                    })
                    .collect(),
            })
            .collect(),
        unproven: result
            .unproven()
            .iter()
            .map(|issue| {
                let column = &pattern.columns()[issue.column];
                Obligation {
                    key: strings(&result.keys()[issue.row]),
                    variable: &pattern.variables()[column.slot.value],
                    class: column.hint.as_ref().unwrap().value.as_str(),
                }
            })
            .collect(),
    };
    serde_json::to_writer_pretty(&mut *out, &answer)?;
    writeln!(out)
}

fn texts<'a>(items: impl IntoIterator<Item = &'a str>) -> Value {
    list(items.into_iter().map(text))
}

/// The prefixes that the request declares.
fn own(request: &Request) -> Value {
    let own = request.vocabularies().iter();
    list(own.map(|(prefix, base)| texts([prefix.as_str(), base.as_str()])))
}

pub fn selection(request: &Request) -> Result<String, String> {
    let columns = texts(request.pattern().names());
    let values = texts(strings(request.selected()));
    write("selection", vec![own(request), columns, values])
}

pub fn human(result: &Observation, proofs: &[Witness]) -> Result<String, String> {
    let request = result.request();
    let pattern = request.pattern();
    let source = request.snapshot();
    let profile = match source.profile.value {
        Profile::None => "none",
        Profile::Subclass => "subclass",
    };
    let hidden: Vec<_> = pattern
        .variables()
        .iter()
        .enumerate()
        .filter(|(i, _)| !pattern.columns().iter().any(|c| c.slot.value == *i))
        .collect();
    let fact = |&i: &usize| {
        let triple = result.occurrence(i).expect("a fact of the proof");
        let terms = triple.map(|t| text(t.as_str()));
        list([Value::Integer(i as i64 + 1)].into_iter().chain(terms))
    };
    let proofs = proofs.iter().map(|proof| {
        let hidden = hidden.iter();
        let bound = hidden.map(|(i, name)| texts([name.as_str(), proof.values[*i].as_str()]));
        let paths = proof.paths.iter().map(|path| list(path.iter().map(fact)));
        list([list(bound), list(paths)].into_iter())
    });
    let page = record([
        ("own", own(request)),
        ("columns", texts(pattern.names())),
        (
            "keys",
            list(result.keys().iter().map(|k| texts(strings(k)))),
        ),
        ("witnesses", Value::Integer(result.witness_count() as i64)),
        (
            "source",
            text(source.resource.value.escape_debug().to_string()),
        ),
        ("profile", text(profile)),
        ("selected", texts(strings(request.selected()))),
        ("proofs", list(proofs)),
    ]);
    write("review", vec![page])
}
