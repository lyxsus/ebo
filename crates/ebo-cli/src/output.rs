use ebo_core::{Iri, Profile, Request};
use ebo_runtime::{Observation, Witness};
use oxrdf::vocab::{rdf, rdfs};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{self, Write},
};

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

pub fn json(out: &mut impl Write, result: &Observation, proofs: &[Witness]) -> io::Result<()> {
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

/// A term as facts and headings write it: `bo`.
fn short(request: &Request, iri: &Iri) -> String {
    let text = written(request, iri);
    match text.strip_prefix("::") {
        Some(bare) => bare.to_owned(),
        None => text,
    }
}

/// A term as an expression writes it: `::bo`.
fn written(request: &Request, iri: &Iri) -> String {
    for (prefix, base) in request.vocabularies() {
        if let Some(suffix) = iri.as_str().strip_prefix(base.as_str())
            && !suffix.is_empty()
            && !suffix.starts_with(|c: char| c.is_ascii_digit())
            && suffix.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            return format!("{prefix}::{suffix}");
        }
    }
    iri.to_string()
}

pub fn selection(request: &Request) -> String {
    let fields = request
        .pattern()
        .names()
        .zip(request.selected())
        .map(|(var, value)| format!("{var} = {}", written(request, value)))
        .collect::<Vec<_>>();
    format!("({})", fields.join(", "))
}

fn triple(request: &Request, [s, p, o]: [&Iri; 3]) -> String {
    let s = short(request, s);
    let o = short(request, o);
    if p.as_str() == rdf::TYPE.as_str() {
        format!("{s}: {o}.")
    } else if p.as_str() == rdfs::SUB_CLASS_OF.as_str()
        && !request.vocabularies().contains_key("rdfs")
    {
        format!("{s} rdfs::subClassOf {o}.")
    } else {
        format!("{s} {} {o}.", short(request, p))
    }
}

fn count(n: usize, singular: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { singular } else { plural })
}

pub fn human(out: &mut impl Write, result: &Observation, proofs: &[Witness]) -> io::Result<()> {
    let request = result.request();
    let pattern = request.pattern();
    let source = request.snapshot();
    let profile = match source.profile.value {
        Profile::None => "none",
        Profile::Subclass => "subclass",
    };
    writeln!(
        out,
        "{} · {} · {} (infer: {profile})",
        count(result.keys().len(), "row", "rows"),
        count(result.witness_count(), "witness", "witnesses"),
        source.resource.value.escape_debug()
    )?;
    let mut rows = vec![pattern.names().map(str::to_owned).collect::<Vec<_>>()];
    rows.extend(
        result
            .keys()
            .iter()
            .map(|key| key.iter().map(|iri| short(request, iri)).collect()),
    );
    let widths: Vec<_> = (0..pattern.columns().len())
        .map(|i| rows.iter().map(|row| row[i].chars().count()).max().unwrap())
        .collect();
    for row in rows {
        if row.is_empty() {
            write!(out, "()")?;
        }
        for (i, field) in row.iter().enumerate() {
            if i + 1 == row.len() {
                write!(out, "{field}")?;
            } else {
                write!(out, "{field:width$}  ", width = widths[i])?;
            }
        }
        writeln!(out)?;
    }
    writeln!(
        out,
        "\nwhy{} · {}",
        selection(request),
        count(proofs.len(), "witness", "witnesses")
    )?;
    for (n, proof) in proofs.iter().enumerate() {
        write!(out, "  {}", n + 1)?;
        for (i, name) in pattern.variables().iter().enumerate() {
            if !pattern.columns().iter().any(|c| c.slot.value == i) {
                write!(out, "  {name} = {}", written(request, &proof.values[i]))?;
            }
        }
        writeln!(out)?;
        for path in &proof.paths {
            let indent = if path.len() > 1 {
                let [s, p, _] = result.occurrence(path[0]).unwrap();
                let target = result.occurrence(*path.last().unwrap()).unwrap()[2];
                writeln!(
                    out,
                    "     {}  (by subclass)",
                    triple(request, [s, p, target])
                )?;
                "       "
            } else {
                "     "
            };
            for &i in path {
                writeln!(
                    out,
                    "{indent}#{}  {}",
                    i + 1,
                    triple(request, result.occurrence(i).unwrap())
                )?;
            }
        }
    }
    Ok(())
}
