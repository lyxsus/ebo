//! Errors for programs: one JSON object for each, with a fix where the message
//! names one.
use crate::Problem;
use ebo_syntax::TextRange;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static WANTED: AtomicBool = AtomicBool::new(false);

/// Print every problem made from now on as one line of JSON.
pub fn report_as_json() {
    WANTED.store(true, Relaxed);
}

pub(crate) fn wanted() -> bool {
    WANTED.load(Relaxed)
}

/// Lines and columns count from 1, columns in characters.
#[derive(Clone, Debug)]
pub struct Span {
    end: (usize, usize),
    text: String,
}

/// The line and column after `before`.
fn after((line, column): (usize, usize), before: &str) -> (usize, usize) {
    let lines = before.matches(['\r', '\n']).count() - before.matches("\r\n").count();
    let last = before.rsplit(['\r', '\n']).next().unwrap().chars().count();
    if lines == 0 {
        (line, column + last)
    } else {
        (line + lines, last + 1)
    }
}

pub(crate) fn span(source: &str, range: TextRange) -> Option<Box<Span>> {
    if !wanted() {
        return None;
    }
    Some(Box::new(Span {
        end: after((1, 1), &source[..usize::from(range.end())]),
        text: source[range].to_owned(),
    }))
}

fn edit(from: (usize, usize), to: (usize, usize), text: String) -> Value {
    json!({"line": from.0, "column": from.1, "endLine": to.0, "endColumn": to.1, "text": text})
}

/// Where `name` last stands as a whole word.
fn word(text: &str, name: &str) -> Option<usize> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    text.rmatch_indices(name)
        .map(|(at, _)| at)
        .find(|&at| {
            !text[..at].ends_with(part) && !text[at + name.len()..].starts_with(part)
        })
}

/// The edit that the message of a name error asks for.
fn fix(message: &str, start: (usize, usize), span: &Span) -> Option<Value> {
    // Replace `old` inside the span.
    let replace = |old: &str, new: String| {
        let at = word(&span.text, old)?;
        let from = after(start, &span.text[..at]);
        Some(edit(from, after(from, old), new))
    };
    if let Some((head, rest)) = message.split_once(". Did you mean ") {
        let near = rest.split_once('?')?.0;
        replace(head.rsplit(' ').next()?, near.to_owned())
    } else if let Some((_, binding)) = message.split_once(". Bind it with ") {
        let binding = binding.split(". ").next()?;
        Some(edit((1, 1), (1, 1), format!("{binding}.\n")))
    } else {
        // Only a qualified name written out, such as `nn::tensor`, can be replaced.
        let (head, home) = message.split_once(". It is in ")?;
        let name = head.split_once(" has no ")?.1;
        let qualified = span.text.ends_with(&format!("::{name}"))
            && !span.text.contains(char::is_whitespace);
        qualified.then(|| edit(start, span.end, format!("{home}::{name}")))
    }
}

pub(crate) fn json(problem: &Problem) -> String {
    let mut parts = problem.site.rsplitn(3, ':');
    let column: Option<usize> = parts.next().and_then(|s| s.parse().ok());
    let line: Option<usize> = parts.next().and_then(|s| s.parse().ok());
    let mut out = json!({
        "code": problem.code,
        "file": parts.next().unwrap_or(&problem.site),
        "line": line,
        "column": column,
        "message": problem.message,
    });
    if let (Some(line), Some(column), Some(span)) = (line, column, &problem.span) {
        out["endLine"] = json!(span.end.0);
        out["endColumn"] = json!(span.end.1);
        if let Some(fix) = fix(&problem.message, (line, column), span) {
            out["fix"] = fix;
        }
    }
    if !problem.notes.is_empty() {
        out["notes"] = json!(problem.notes);
    }
    out.to_string()
}
