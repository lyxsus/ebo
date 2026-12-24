//! Language tools written in Ebo. The Ebo sources beside this file do the
//! work, the parser that loads every program among them.
mod boot;
pub(crate) use boot::shipped;

use crate::program::{Value, trusted_call};
use ebo_modules::{Program, Source};
use ebo_syntax::{Diagnostic, Entry, Parse};

const LEXER: &str = include_str!("lexer.ebo");
const PARSER: &str = include_str!("parser.ebo");
const FORMAT: &str = include_str!("format.ebo");

fn library(name: &str, text: &str) -> Result<Program, String> {
    Program::link(shipped(name, text), |_, path| match path {
        "src::lexer" => Ok(shipped("lexer.ebo", LEXER)),
        "src::parser" => Ok(shipped("parser.ebo", PARSER)),
        _ => Err(format!("unsupported embedded dependency {path}")),
    })
    .map_err(|e| e.to_string())
}

fn formatted(source: &str, entry: Entry) -> Result<String, String> {
    let program = library("format.ebo", FORMAT)?;
    let arguments = vec![
        Value::String(source.into()),
        Value::String(format!("{entry:?}")),
    ];
    let Value::Record(answer) =
        trusted_call(&program, "formatted", arguments).map_err(|e| e.to_string())?
    else {
        return Err("the formatter returned no record".into());
    };
    match (answer.get("ok"), answer.get("text"), answer.get("message")) {
        (Some(Value::Bool(true)), Some(Value::String(text)), _) => Ok(text.to_string()),
        (_, _, Some(Value::String(message))) => Err(message.to_string()),
        _ => Err("the formatter returned an unexpected record".into()),
    }
}

/// Format a complete input. Incomplete ones return their first diagnostic.
/// The formatter in `format.ebo` checks that the result keeps the syntax tree.
pub fn format(parsed: &Parse) -> Result<String, Diagnostic> {
    if let Some(error) = parsed.diagnostics.first() {
        return Err(error.clone());
    }
    let root = parsed.root();
    formatted(&root.text().to_string(), parsed.entry()).map_err(|message| Diagnostic {
        code: "F001",
        range: root.text_range(),
        message,
    })
}
