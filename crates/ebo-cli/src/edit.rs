//! `ebo edit`: change one definition of a program and leave the rest as it is.
//! A definition's id is its path of names, such as `report::total`, so an edit
//! elsewhere in the file does not change it.
use crate::{host::Host, write_stdout};
use ebo_modules::{Program, Site};
use ebo_syntax::{Entry, Kind, Node, TextRange, TextSize, ast::Definition, parse};
use serde_json::{Value, json};
use std::{fs, io::Read};

struct Found {
    id: String,
    name: TextRange,
    /// From `pub` or the name through the period, with the comment above.
    whole: TextRange,
}

fn statement(node: &Node) -> TextRange {
    let mut start = node.text_range().start();
    let mut end = node.text_range().end();
    let mut lines = 0;
    let mut before = node.prev_sibling_or_token();
    while let Some(item) = before {
        match item.kind() {
            Kind::PubKw => start = item.text_range().start(),
            Kind::Comment if lines == 1 => {
                start = item.text_range().start();
                lines = 0;
            }
            Kind::Space => {
                lines += item.to_string().matches('\n').count();
                if lines > 1 {
                    break;
                }
            }
            _ => break,
        }
        before = item.prev_sibling_or_token();
    }
    let mut after = node.next_sibling_or_token();
    while let Some(item) = after {
        match item.kind() {
            Kind::Space | Kind::Comment => after = item.next_sibling_or_token(),
            Kind::Dot => {
                end = item.text_range().end();
                break;
            }
            _ => break,
        }
    }
    TextRange::new(start, end)
}

fn definitions(root: &Node) -> Vec<Found> {
    root.descendants()
        .filter_map(Definition::cast)
        .filter_map(|definition| {
            let name = definition.name()?;
            let node = definition.syntax();
            let mut path: Vec<_> = node
                .ancestors()
                .filter_map(Definition::cast)
                .filter_map(|d| Some(d.name()?.text().to_owned()))
                .collect();
            path.reverse();
            Some(Found {
                id: path.join("::"),
                name: name.text_range(),
                whole: statement(node),
            })
        })
        .collect()
}

fn syntax(source: &str) -> Result<Node, String> {
    let parsed = parse(source, Entry::Program);
    match parsed.diagnostics.first() {
        None => Ok(parsed.root()),
        Some(d) => Err(format!(
            "{} [{}] {}",
            ebo_modules::Source::new("edited", source).site(d.range),
            d.code,
            d.message
        )),
    }
}

fn find<'a>(all: &'a [Found], id: &str) -> Result<&'a Found, String> {
    all.iter().find(|d| d.id == id).ok_or_else(|| {
        let known: Vec<_> = all.iter().map(|d| d.id.as_str()).collect();
        format!("no definition {id}. The file has: {}", known.join(", "))
    })
}

fn link(path: &str, source: &str) -> Result<Program, String> {
    let (mut host, entry) = Host::open(path, source, false)?;
    Program::link(entry, |from, request| host.import(from, request)).map_err(|e| e.to_string())
}

/// What is wrong with a program, one record each.
fn problems(path: &str, source: &str) -> Vec<Value> {
    let said = match link(path, source) {
        Ok(program) => ebo_runtime::static_check::analyze(&program)
            .diagnostics
            .iter()
            .map(|(_, d)| d.to_string())
            .collect(),
        Err(e) => vec![e],
    };
    said.into_iter()
        .map(|line| serde_json::from_str(&line).unwrap_or(Value::String(line)))
        .collect()
}

/// New source for a statement, from the argument or from standard input.
fn given(argument: &str) -> Result<String, String> {
    let mut text = argument.to_owned();
    if argument == "-" {
        text.clear();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
    }
    let mut text = text.trim().to_owned();
    if !text.ends_with('.') {
        text.push('.');
    }
    Ok(text)
}

fn renamed(path: &str, source: &str, target: &Found, new: &str) -> Result<String, String> {
    let program = link(path, source)?;
    let usages = program.usages();
    let site = Site {
        module: 0,
        range: target.name,
    };
    let mut sites = program.rename(&usages, site, new)?;
    if sites.iter().any(|s| s.module != 0) {
        return Err("another file uses this name, so it has to be edited too".into());
    }
    sites.sort_by_key(|s| s.range.start());
    sites.dedup_by_key(|s| s.range.start());
    let mut text = source.to_owned();
    for s in sites.iter().rev() {
        text.replace_range(std::ops::Range::<usize>::from(s.range), new);
    }
    Ok(text)
}

/// The indentation of the line that `at` is on.
fn indent(source: &str, at: TextSize) -> &str {
    let at = usize::from(at);
    let line = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let text = &source[line..at];
    &text[..text.len() - text.trim_start().len()]
}

const USAGE: &str = "usage: ebo edit FILE list\n       ebo edit FILE show ID\n       \
    ebo edit FILE replace ID SOURCE\n       ebo edit FILE insert SOURCE [--after ID]\n       \
    ebo edit FILE delete ID\n       ebo edit FILE rename ID NAME\nSOURCE may be - for standard input.";

pub fn run(args: Vec<String>) -> Result<bool, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let [path, operation, rest @ ..] = words.as_slice() else {
        return Err(USAGE.into());
    };
    let source = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let root = syntax(&source)?;
    let all = definitions(&root);
    let range = std::ops::Range::<usize>::from;
    let mut text = source.clone();
    match (*operation, rest) {
        ("list", []) => {
            let file = ebo_modules::Source::new(*path, source.as_str());
            let rows: Vec<_> = all
                .iter()
                .map(|d| {
                    let site = file.site(d.name);
                    let mut at = site.rsplit(':');
                    let column: Option<usize> = at.next().and_then(|s| s.parse().ok());
                    let line: Option<usize> = at.next().and_then(|s| s.parse().ok());
                    json!({"id": d.id, "line": line, "column": column})
                })
                .collect();
            return write_stdout(&format!("{}\n", Value::Array(rows)));
        }
        ("show", [id]) => {
            let found = find(&all, id)?;
            return write_stdout(&format!("{}\n", &source[range(found.whole)]));
        }
        ("replace", [id, new]) => {
            let found = find(&all, id)?;
            text.replace_range(range(found.whole), &given(new)?);
        }
        ("delete", [id]) => {
            let found = find(&all, id)?;
            let mut span = range(found.whole);
            // Take the line too, if nothing else is on it.
            let before = source[..span.start].trim_end_matches([' ', '\t']).len();
            let after = span.end + source[span.end..].len()
                - source[span.end..].trim_start_matches([' ', '\t']).len();
            if (before == 0 || source[..before].ends_with('\n'))
                && source[after..].starts_with('\n')
            {
                span = before..after + 1;
            }
            text.replace_range(span, "");
        }
        ("insert", [new]) => {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&given(new)?);
            text.push('\n');
        }
        ("insert", [new, "--after", id]) => {
            let found = find(&all, id)?;
            let added = format!("\n{}{}", indent(&source, found.whole.start()), given(new)?);
            text.insert_str(usize::from(found.whole.end()), &added);
        }
        ("rename", [id, new]) => {
            let found = find(&all, id)?;
            text = renamed(path, &source, found, new)?;
        }
        _ => return Err(USAGE.into()),
    }
    // Never leave a file that does not parse.
    syntax(&text)
        .map_err(|e| format!("the edit was not made, since the result would not parse: {e}"))?;
    let next = format!("{path}.edit");
    fs::write(&next, &text)
        .and_then(|()| fs::rename(&next, path))
        .map_err(|e| format!("{path}: {e}"))?;
    ebo_modules::report_as_json();
    let problems = problems(path, &text);
    write_stdout(&format!("{}\n", json!({"ok": true, "problems": problems})))
}
