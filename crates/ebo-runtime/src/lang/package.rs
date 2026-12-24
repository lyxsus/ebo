//! Module paths and version requirements, answered by `package.ebo`.
//
// `ebo_modules::package` declares `ebo_package`, because the evaluator that
// runs it sits above that crate.
use super::boot::link;
use crate::program::{Value, fast::Shipped, portable};
use serde_json::Value as Json;

fn program() -> Shipped {
    Shipped::saved(include_bytes!("boot/package.code"), || {
        link("package.ebo", super::PACKAGE)
    })
}

/// Call a function of `package.ebo`, whose answer says whether it succeeded.
#[unsafe(no_mangle)]
fn ebo_package(function: &'static str, arguments: Vec<Json>) -> Result<Json, String> {
    thread_local! {
        static PROGRAM: Shipped = program();
    }
    let arguments = arguments
        .into_iter()
        .map(portable::decode)
        .collect::<Result<Vec<Value>, _>>()?;
    let answer = PROGRAM
        .with(|program| program.call(function, arguments))
        .map_err(|e| e.to_string())?;
    let answer = portable::encode(answer)?;
    match (&answer["ok"], &answer["message"]) {
        (Json::Bool(true), _) => Ok(answer),
        (_, Json::String(message)) => Err(message.clone()),
        _ => Err("the package rules returned an unexpected value".into()),
    }
}
