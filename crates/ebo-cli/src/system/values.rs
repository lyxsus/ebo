//! Values that go between a program and its host.
use ebo_runtime::program::Value;

type Result<T> = std::result::Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub use ebo_runtime::program::host_values::{field, list, record, text, word};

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
