//! Language tools written in Ebo. The Ebo sources beside this file do the
//! work, the parser that loads every program among them.
mod boot;
mod editor;
pub mod federation;
mod host;
mod package;
mod print;
mod sparql;
#[cfg(not(target_family = "wasm"))]
pub mod trees;
pub(crate) use boot::shipped;
pub use editor::editor;
pub use host::{Host, Tool};
pub use print::write;
pub use sparql::sparql;

use crate::program::{Value, fast::Shipped};
use ebo_modules::Program;
use ebo_syntax::{Diagnostic, Parse};

const LEXER: &str = include_str!("lexer.ebo");
const PARSER: &str = include_str!("parser.ebo");
const FORMAT: &str = include_str!("format.ebo");
const EDITOR: &str = include_str!("editor.ebo");
const PRINT: &str = include_str!("print.ebo");
const REPORT: &str = include_str!("report.ebo");
const PACKAGE: &str = include_str!("package.ebo");
const GRANTS: &str = include_str!("grants.ebo");
const REVISIONS: &str = include_str!("revisions.ebo");
const FUNCTIONS: &str = include_str!("functions.ebo");
const CALLS: &str = include_str!("calls.ebo");
const NAMES: &str = include_str!("names.ebo");
const LOCK: &str = include_str!("lock.ebo");
const SOURCES: &str = include_str!("sources.ebo");
const PROJECT: &str = include_str!("project.ebo");
const RESOLVE: &str = include_str!("resolve.ebo");
const STEPS: &str = include_str!("steps.ebo");
const SPARQL: &str = include_str!("sparql.ebo");
const CHOICES: &str = include_str!("choices.ebo");

#[cfg(test)]
fn library(name: &str, text: &str) -> Result<Program, String> {
    Program::link(shipped(name, text), |_, path| match path {
        "src::lexer" => Ok(shipped("lexer.ebo", LEXER)),
        "src::parser" => Ok(shipped("parser.ebo", PARSER)),
        _ => Err(format!("unsupported embedded dependency {path}")),
    })
    .map_err(|e| e.to_string())
}

/// The code that a tool in this directory starts from, saved beside the trees.
/// Nothing if the program needs more than such code can hold.
pub fn prepared(program: &Program) -> Option<Vec<u8>> {
    crate::program::fast::prepared(program)
}

/// Format a complete input. Incomplete ones return their first diagnostic.
pub fn format(parsed: &Parse) -> Result<String, Diagnostic> {
    if let Some(error) = parsed.diagnostics.first() {
        return Err(error.clone());
    }
    let root = parsed.root();
    let source = root.text().to_string();
    formatted(&source, parsed).map_err(|message| Diagnostic {
        code: "F001",
        range: root.text_range(),
        message,
    })
}

/// Lay out the source and check that the result keeps the syntax tree.
fn formatted(source: &str, parsed: &Parse) -> Result<String, String> {
    thread_local! {
        static PROGRAM: Shipped = Shipped::saved(
            include_bytes!("boot/format.code"),
            || boot::link("format.ebo", FORMAT),
        );
    }
    let call = |name, arguments| {
        PROGRAM.with(|program| program.call(name, arguments).map_err(|e| e.to_string()))
    };
    let before = boot::value(parsed);
    let Value::String(text) = call("layout", vec![before.clone()])? else {
        return Err("the formatter returned no text".into());
    };
    if text.as_str() == source {
        return Ok(source.into());
    }
    let after = ebo_syntax::parse(&text, parsed.entry());
    let kept = after.diagnostics.is_empty()
        && matches!(
            call("same", vec![before, boot::value(&after)])?,
            Value::Bool(true)
        );
    kept.then(|| text.to_string())
        .ok_or_else(|| "formatting would change the syntax tree".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["target", "node_modules", ".git", "dist"].contains(&name.as_str()) {
                    sources(&path, found);
                }
            } else if name.ends_with(".ebo") {
                found.push(path);
            }
        }
    }

    /// The compact form runs both tools without help, and every answer is the
    /// evaluator's. Half of each source exercises error recovery.
    fn agree(limit: u64) {
        let mut paths = vec![];
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
            &mut paths,
        );
        paths.retain(|p| p.metadata().is_ok_and(|m| m.len() < limit));
        paths.sort();
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
        std::thread::scope(|scope| {
            for worker in 0..workers {
                let paths = &paths;
                scope.spawn(move || {
                    let tool = Shipped::new(library("format.ebo", FORMAT).unwrap());
                    let parser = Shipped::new(library("parser.ebo", PARSER).unwrap());
                    for path in paths.iter().skip(worker).step_by(workers) {
                        let text = std::fs::read_to_string(path).unwrap();
                        let half = text.chars().take(text.chars().count() / 2).collect();
                        for (source, entry) in [
                            (text.clone(), "Program"),
                            (half, "Program"),
                            (text, "Expression"),
                        ] {
                            let arguments = || {
                                vec![
                                    Value::String(source.clone().into()),
                                    Value::String(entry.into()),
                                ]
                            };
                            let mut calls = vec![(&parser, "parse", arguments())];
                            let parsed = parser.reference("parse", arguments()).unwrap();
                            if matches!(&parsed, Value::Record(fields)
                                if matches!(fields.get("diagnostics"), Some(Value::List(found)) if found.is_empty()))
                            {
                                calls.push((&tool, "layout", vec![parsed.clone()]));
                                calls.push((&tool, "same", vec![parsed.clone(), parsed]));
                            }
                            for (tool, name, arguments) in calls {
                                let quick = tool.quick(name, arguments.clone());
                                let quick = quick.unwrap_or_else(|| {
                                    panic!("{name} gave up on {path:?} as {entry}")
                                });
                                let known = tool.reference(name, arguments).unwrap();
                                assert!(
                                    crate::program::fast::equal(&quick, &known),
                                    "{name} differs on {path:?} as {entry}"
                                );
                            }
                        }
                    }
                });
            }
        });
    }

    #[test]
    fn the_compact_form_answers_like_the_evaluator() {
        agree(if cfg!(debug_assertions) { 60 } else { 700 });
    }

    /// Every source in the repository. Takes many minutes.
    #[test]
    #[ignore]
    fn the_compact_form_answers_like_the_evaluator_everywhere() {
        agree(u64::MAX);
    }
}
