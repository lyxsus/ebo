//! Answers of the language server, written by `editor.ebo`.
use super::boot::link;
use crate::program::{fast::Shipped, portable};
use serde_json::Value as Json;

/// Call a function of `editor.ebo`.
pub fn editor(function: &'static str, arguments: Vec<Json>) -> Result<Json, String> {
    thread_local! {
        static PROGRAM: Shipped = Shipped::saved(
            include_bytes!("boot/editor.code"),
            || link("editor.ebo", super::EDITOR),
        );
    }
    let arguments = arguments
        .into_iter()
        .map(portable::decode)
        .collect::<Result<_, _>>()?;
    let answer = PROGRAM.with(|program| program.call(function, arguments));
    Ok(portable::encode(answer.map_err(|e| e.to_string())?)?)
}
