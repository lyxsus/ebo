//! Datasets as values that a command passes on without looking inside.
use super::{err, field, items, list, record, text, word};
use crate::app::Result;
use ebo_data::Dataset;
use ebo_runtime::{program::Value, view::Data};
use oxrdf::{GraphName, NamedNode, Triple};
use std::rc::Rc;

pub fn parse(text: &str) -> Result<Dataset> {
    Dataset::parse(text).map_err(|e| e.message)
}

fn graph(label: &Value, data: Dataset) -> Result<Value> {
    Ok(Value::Graph(Rc::new(Data::new(
        word(label)?.to_owned(),
        data,
    ))))
}

pub fn count(items: usize) -> Value {
    Value::Integer(items as i64)
}

fn counts(data: &Dataset) -> [(&'static str, Value); 4] {
    [
        ("graphs", count(data.graphs().len())),
        ("named", count(data.named_graphs().len())),
        ("quads", count(data.triple_count())),
        ("blanks", count(data.blank_count())),
    ]
}

/// The data of a file in a form that means the same without the file.
fn durable(path: &str) -> Result<String> {
    let text = std::fs::read_to_string(path).map_err(err)?;
    let parsed = ebo_syntax::parse(&text, ebo_syntax::Entry::Dataset);
    if parsed.root().children().any(|n| {
        n.kind() == ebo_syntax::Kind::Namespace && n.first_token().is_some_and(|t| t.text() == "::")
    }) {
        return Ok(text);
    }
    let iri = crate::packages::resource(path)?;
    let data = Dataset::from_parse_at(&parsed, &iri).map_err(|d| d.message)?;
    let durable = data.to_ebo();
    crate::data::warn_file(&durable);
    Ok(durable)
}

/// Take away and add the data of each edit in turn.
fn edit(base: &str, edits: &[Value]) -> Result<String> {
    let mut data = parse(base)?;
    for edit in edits {
        let [delete, insert] = items(edit)? else {
            return Err("invalid edit".into());
        };
        let remove = parse(word(delete)?)?;
        for (name, graph) in remove.graphs() {
            if graph.triples().len() > 0 {
                data = data
                    .difference_at(name, &remove.select(name).unwrap())
                    .ok_or("missing graph")?;
            }
        }
        data = data.merge(&parse(word(insert)?)?);
    }
    Ok(data.to_ebo())
}

pub fn perform(primitive: &str, value: &Value) -> Result<Value> {
    Ok(match primitive {
        "dataset" => graph(field(value, "label")?, parse(word(field(value, "text")?)?)?)?,
        // From rows of subject, predicate, object and graph.
        "datasetOf" => {
            let mut quads = vec![];
            for row in items(field(value, "rows")?)? {
                let row = items(row)?.iter().map(word).collect::<Result<Vec<_>>>()?;
                let [triple @ .., name] = row.as_slice() else {
                    return Err("invalid quad".into());
                };
                let triple: Triple = triple.join(" ").parse().map_err(err)?;
                let name = match *name {
                    "DEFAULT" => GraphName::DefaultGraph,
                    name => GraphName::NamedNode(name.parse::<NamedNode>().map_err(err)?),
                };
                quads.push(triple.in_graph(name));
            }
            let data = Dataset::from_quads([], quads);
            let [_, _, quads, blanks] = counts(&data);
            record([
                ("data", graph(field(value, "label")?, data)?),
                quads,
                blanks,
            ])
        }
        "datasetText" => match value {
            Value::Graph(data) => text(data.dataset.to_ebo()),
            _ => return Err("expected a graph".into()),
        },
        "countRdf" => record(counts(&parse(word(value)?)?)),
        "quads" => {
            let parsed;
            let data = match value {
                Value::Graph(data) => &data.dataset,
                source => {
                    parsed = parse(word(source)?)?;
                    &parsed
                }
            };
            let (mut rows, mut longest) = (vec![], 0);
            for (name, graph) in data.graphs() {
                for t in graph.triples() {
                    let row = [
                        t.subject.to_string(),
                        t.predicate.to_string(),
                        t.object.to_string(),
                        name.to_string(),
                    ];
                    longest = longest.max(row.iter().map(String::len).sum());
                    rows.push(list(row.into_iter().map(text)));
                }
            }
            let [graphs, _, _, blanks] = counts(data);
            record([
                ("rows", list(rows.into_iter())),
                // The most bytes that a row has.
                ("longest", count(longest)),
                graphs,
                blanks,
            ])
        }
        "editText" => text(edit(
            word(field(value, "text")?)?,
            items(field(value, "edits")?)?,
        )?),
        "durableData" => text(durable(word(value)?)?),
        _ => return Err(format!("unknown primitive {primitive}")),
    })
}
