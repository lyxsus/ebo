//! SPARQL queries and updates, read by `sparql.ebo`.
use super::boot::link;
use crate::program::{Value, fast::Shipped};

/// The algebra of a query or an update, or where and why the text is not one.
/// `sparql.ebo` describes the value.
pub fn sparql(text: &str, update: bool) -> Result<Value, String> {
    thread_local! {
        static PROGRAM: Shipped = Shipped::saved(
            include_bytes!("boot/sparql.code"),
            || link("sparql.ebo", super::SPARQL),
        );
    }
    let name = if update { "update" } else { "query" };
    PROGRAM
        .with(|program| program.call(name, vec![Value::String(text.into())]))
        .map_err(|e| e.to_string())
}
