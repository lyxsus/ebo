//! The request that `answer` of main.ebo takes: what `plan.ebo` made of the
//! query, and what only the host knows.
use crate::sparql::algebra::QueryDataset;
use crate::{R, data};
use ebo_runtime::program::Value;
use oxrdf::{BlankNode, Literal, NamedNode, vocab::xsd};

pub fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn text(s: &str) -> Value {
    Value::String(s.into())
}

pub fn request(
    node: Value,
    dataset: Option<&QueryDataset>,
    union: bool,
    stated: bool,
    [rep, same]: [i64; 2],
) -> R<Value> {
    let graphs = |list_of: &[NamedNode]| -> R<Value> {
        let slots = list_of.iter().map(|n| {
            Ok(record([
                ("open", Value::Bool(false)),
                ("name", text("")),
                ("key", text(&data::key(&n.clone().into())?)),
                ("inline", Value::Integer(data::NONE)),
                ("current", Value::Bool(false)),
            ]))
        });
        Ok(Value::List(slots.collect::<R<Vec<_>>>()?.into()))
    };
    let named = dataset.and_then(|d| d.named.as_deref());
    let now = Literal::new_typed_literal(now(), xsd::DATE_TIME);
    Ok(record([
        ("node", node),
        ("rep", Value::Integer(rep)),
        ("same", Value::Integer(same)),
        (
            "dataset",
            record([
                ("given", Value::Bool(dataset.is_some())),
                ("union", Value::Bool(union)),
                ("graphs", graphs(dataset.map_or(&[], |d| &d.default))?),
                ("named", graphs(named.unwrap_or(&[]))?),
                ("everyNamed", Value::Bool(named.is_none())),
                // Whether to leave out what was derived.
                ("stated", Value::Bool(stated)),
            ]),
        ),
        ("now", text(&data::key(&now.into())?)),
        // Random for each request.
        ("seed", text(BlankNode::default().as_str())),
    ]))
}

/// The time in UTC, as xsd:dateTime writes it.
fn now() -> String {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = since.as_secs() as i64;
    let (days, time) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
    format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        ebo_runtime::program::date(days),
        time / 3600,
        time / 60 % 60,
        time % 60,
        since.subsec_millis()
    )
}
