//! The values that pass between the engine and the Ebo program of the command
//! line and the server.
use crate::R;
use ebo_runtime::program::Value;

pub fn field<'a>(value: &'a Value, name: &str) -> R<&'a Value> {
    match value {
        Value::Record(fields) => fields.get(name),
        _ => None,
    }
    .ok_or_else(|| format!("missing {name}").into())
}

pub fn word(value: &Value) -> R<&str> {
    match value {
        Value::String(text) => Ok(text.as_str()),
        _ => Err("expected a text".into()),
    }
}

/// A field that may be null.
pub fn optional<'a>(value: &'a Value, name: &str) -> R<Option<&'a Value>> {
    Ok(match field(value, name)? {
        Value::Null => None,
        found => Some(found),
    })
}

pub fn flag(value: &Value, name: &str) -> R<bool> {
    Ok(matches!(field(value, name)?, Value::Bool(true)))
}

/// A whole number of up to 64 bits.
pub fn number(value: &Value) -> R<u64> {
    match value {
        Value::Integer(n) => Ok(u64::try_from(*n)?),
        // The command line has checked that it is at most 64 bits.
        other => Ok(ebo_runtime::program::encode(other.clone())?
            .to_string()
            .parse()?),
    }
}

pub fn words(value: &Value) -> R<Vec<String>> {
    match value {
        Value::List(items) => items.iter().map(|v| Ok(word(v)?.to_owned())).collect(),
        _ => Err("expected a list".into()),
    }
}

pub fn text(text: impl Into<String>) -> Value {
    Value::String(text.into().into())
}

pub fn list(items: impl Iterator<Item = Value>) -> Value {
    Value::List(items.collect::<Vec<_>>().into())
}

pub fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
