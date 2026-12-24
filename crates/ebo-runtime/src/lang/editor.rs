//! Answers of the language server, written by `editor.ebo`.
use super::boot::saved;
use crate::program::{fast::Shipped, portable};
use ebo_modules::Program;
use serde_json::Value as Json;

/// Call a function of `editor.ebo`.
pub fn editor(function: &'static str, arguments: Vec<Json>) -> Result<Json, String> {
    thread_local! {
        static PROGRAM: Shipped = Shipped::new(
            saved("editor.ebo", super::EDITOR)
                .and_then(|root| {
                    Program::link(root, |_, path| Err(format!("no source {path}")))
                        .map_err(|e| e.to_string())
                })
                .expect("the editor rules load"),
        );
    }
    let arguments = arguments
        .into_iter()
        .map(portable::decode)
        .collect::<Result<_, _>>()?;
    let answer = PROGRAM.with(|program| program.call(function, arguments));
    Ok(portable::encode(answer.map_err(|e| e.to_string())?)?)
}
