use super::Error;
use oxrdf::{BlankNode, NamedNode, Term, Variable, vocab::rdf};
use serde::{Deserialize, Deserializer, de};
use sparesults::{QueryResultsFormat, QueryResultsParser, SliceQueryResultsParserOutput};
use std::collections::{HashMap, HashSet};

pub(super) fn decode(
    bytes: &[u8],
    vars: &[Variable],
    source: &super::Source,
) -> Result<Vec<Vec<Option<Term>>>, Error> {
    // sparesults can overwrite duplicate keys and finish early for results-first
    // documents. Check the entire JSON shape before allocating dense rows.
    let doc: Select = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
    let columns: HashMap<_, _> = vars
        .iter()
        .enumerate()
        .map(|(i, v)| (v.as_str(), i))
        .collect();
    if columns.len() != vars.len()
        || doc.head.vars.len() != vars.len()
        || doc.head.vars.iter().collect::<HashSet<_>>().len() != vars.len()
        || doc
            .head
            .vars
            .iter()
            .any(|v| !columns.contains_key(v.as_str()))
        || doc
            .head
            .link
            .into_iter()
            .any(|iri| NamedNode::new(iri).is_err())
    {
        return Err(Error::Malformed);
    }
    if doc.results.bindings.len() > source.max_rows {
        return Err(Error::RowLimit);
    }

    if doc.results.bindings.len().saturating_mul(vars.len()) > source.max_cells {
        return Err(Error::CellLimit);
    }
    let SliceQueryResultsParserOutput::Solutions(solutions) =
        QueryResultsParser::from_format(QueryResultsFormat::Json)
            .for_slice(bytes)
            .map_err(|_| Error::Malformed)?
    else {
        return Err(Error::Malformed);
    };
    let mut blanks = HashMap::<BlankNode, BlankNode>::new();
    let mut rows = Vec::with_capacity(doc.results.bindings.len());
    for (index, solution) in solutions.enumerate() {
        if index % 64 == 0 {
            super::checkpoint()?;
        }
        let solution = solution.map_err(|_| Error::Malformed)?;
        let mut row = vec![None; vars.len()];
        for (var, term) in &solution {
            let i = *columns.get(var.as_str()).ok_or(Error::Malformed)?;
            row[i] = Some(match term {
                Term::BlankNode(id) => {
                    Term::BlankNode(blanks.entry(id.clone()).or_default().clone())
                }
                _ => term.clone(),
            });
        }
        rows.push(row);
    }
    if rows.len() != doc.results.bindings.len() {
        return Err(Error::Malformed);
    }
    Ok(rows)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Select {
    head: Head,
    results: Results,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    vars: Vec<String>,
    #[serde(default)]
    link: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Results {
    bindings: Vec<Binding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "value")]
    _value: String,
    #[serde(rename = "xml:lang")]
    lang: Option<String>,
    datatype: Option<String>,
}

// Keep only the row count. The typed parser checks RDF syntax and variable names.
struct Binding;

impl<'de> Deserialize<'de> for Binding {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(Binding)
    }
}

impl<'de> de::Visitor<'de> for Binding {
    type Value = Self;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a SELECT solution object")
    }

    fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self, M::Error> {
        let mut seen = HashSet::new();
        while let Some((name, cell)) = map.next_entry::<String, Cell>()? {
            let valid = match (cell.kind.as_str(), cell.lang, cell.datatype) {
                ("literal", _, None) | ("uri" | "bnode", None, None) => true,
                ("literal", None, Some(dt)) => {
                    dt != rdf::LANG_STRING.as_str() && dt != rdf::DIR_LANG_STRING.as_str()
                }
                _ => false,
            };
            if !valid || !seen.insert(name) {
                return Err(de::Error::custom("invalid or duplicate SELECT binding"));
            }
        }
        Ok(self)
    }
}
