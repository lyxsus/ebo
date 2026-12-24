//! Values that go between a program and its host.
use ebo_runtime::program::Value;

type Result<T> = std::result::Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn text(value: impl Into<String>) -> Value {
    Value::String(value.into().into())
}

pub fn list(items: impl Iterator<Item = Value>) -> Value {
    Value::List(items.collect::<Vec<_>>().into())
}

pub fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

pub fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value> {
    match value {
        Value::Record(fields) => fields.get(name),
        _ => None,
    }
    .ok_or_else(|| format!("missing {name}"))
}

pub fn word(value: &Value) -> Result<&str> {
    match value {
        Value::String(text) => Ok(text.as_str()),
        _ => Err("expected a text".into()),
    }
}

pub fn size(value: &Value) -> Result<usize> {
    match value {
        Value::Integer(n) => usize::try_from(*n).map_err(err),
        _ => Err("expected a size".into()),
    }
}

pub fn items(value: &Value) -> Result<&[Value]> {
    match value {
        Value::List(items) => Ok(items),
        _ => Err("expected a list".into()),
    }
}
