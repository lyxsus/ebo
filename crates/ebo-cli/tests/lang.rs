//! The language tools written in Ebo, in `lang/`, give the same answers as
//! the Rust they replace. Every Ebo source in the repository is an input, and
//! so are pieces of them, which exercise error recovery.
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Caller, Value, offline_calls};
use ebo_syntax::{Entry, Kind, Node};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn program(main: &str) -> Program {
    let dir = root().join("lang");
    let read = |name: &str| {
        let text = std::fs::read_to_string(dir.join(name)).map_err(|e| e.to_string())?;
        Ok::<_, String>(Source::new(name, &text))
    };
    Program::link(read(main).unwrap(), |_, path| {
        let name = path.trim_start_matches("./").trim_start_matches("src::");
        read(&format!("{}.ebo", name.trim_end_matches(".ebo")))
    })
    .unwrap()
}

fn sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["target", "node_modules", ".git", "dist"].contains(&name.as_str()) {
                    walk(&path, found);
                }
            } else if name.ends_with(".ebo") {
                found.push(path);
            }
        }
    }
    let mut paths = vec![];
    walk(&root(), &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (p, text)
        })
        .collect()
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    let Value::Record(fields) = value else {
        panic!("expected a record with {name}")
    };
    &fields[name]
}
fn list(value: &Value) -> Vec<&Value> {
    let Value::List(items) = value else {
        panic!("expected a list")
    };
    items.iter().collect()
}
fn text(value: &Value) -> &str {
    let Value::String(s) = value else {
        panic!("expected text")
    };
    s
}
fn int(value: &Value) -> usize {
    let Value::Integer(n) = value else {
        panic!("expected a whole number")
    };
    *n as usize
}

/// A tree without spaces and comments, one line for each node or token.
fn rust_tree(node: &Node, depth: usize, out: &mut String) {
    out.push_str(&format!("{}{:?}\n", " ".repeat(depth), node.kind()));
    for child in node.children_with_tokens() {
        match child {
            rowan::NodeOrToken::Node(n) => rust_tree(&n, depth + 1, out),
            rowan::NodeOrToken::Token(t) if !matches!(t.kind(), Kind::Space | Kind::Comment) => out
                .push_str(&format!(
                    "{}{:?} {:?}\n",
                    " ".repeat(depth + 1),
                    t.kind(),
                    t.text()
                )),
            _ => (),
        }
    }
}

fn ebo_tree(parse: &Value, node: &Value, sig: &[&Value], depth: usize, out: &mut String) {
    let tokens = list(field(parse, "tokens"));
    let pad = " ".repeat(depth);
    let kind = text(field(node, "node"));
    match kind {
        "" | "PubKw" => {
            let token = sig[int(field(node, "at"))];
            let name = if kind.is_empty() {
                text(field(token, "kind"))
            } else {
                kind
            };
            out.push_str(&format!("{pad}{name} {:?}\n", text(field(token, "text"))));
        }
        "QuotedText" => {
            let from = int(field(node, "at"));
            let to = int(list(field(node, "kids"))[0]);
            let body: String = tokens[from..to]
                .iter()
                .map(|t| text(field(t, "text")))
                .collect();
            out.push_str(&format!("{pad}QuotedText {body:?}\n"));
        }
        _ => {
            out.push_str(&format!("{pad}{kind}\n"));
            for child in list(field(node, "kids")) {
                ebo_tree(parse, child, sig, depth + 1, out);
            }
        }
    }
}

fn rust_answer(source: &str, entry: Entry) -> String {
    let parsed = ebo_syntax::parse(source, entry);
    let mut out = String::new();
    rust_tree(&parsed.root(), 0, &mut out);
    for d in &parsed.diagnostics {
        out.push_str(&format!(
            "{} {} {}\n",
            d.code,
            u32::from(d.range.start()),
            d.message
        ));
    }
    out
}

fn ebo_answer(call: &mut Caller<'_>, source: &str, entry: Entry) -> String {
    let parse = call(
        "parse",
        vec![
            Value::String(source.into()),
            Value::String(format!("{entry:?}")),
        ],
    )
    .unwrap_or_else(|e| panic!("{e}\non:\n{source}"));
    let tokens = list(field(&parse, "tokens"));
    let raw: Vec<usize> = list(field(&parse, "raw")).into_iter().map(int).collect();
    let sig: Vec<&Value> = raw.iter().filter_map(|&i| tokens.get(i).copied()).collect();
    let mut out = String::new();
    ebo_tree(&parse, field(&parse, "root"), &sig, 0, &mut out);
    for d in list(field(&parse, "diagnostics")) {
        let at = raw[int(field(d, "token"))];
        let start: usize = tokens[..at]
            .iter()
            .map(|t| text(field(t, "text")).len())
            .sum();
        out.push_str(&format!(
            "{} {start} {}\n",
            text(field(d, "code")),
            text(field(d, "message"))
        ));
    }
    out
}

/// Cut a source so that it no longer parses: drop its end, or one line.
fn broken(source: &str) -> Vec<String> {
    let mut cuts = vec![];
    let ends: Vec<usize> = source.char_indices().map(|(i, _)| i).collect();
    for part in [3, 7] {
        let at = ends.len() * part / 10;
        cuts.push(source[..ends[at]].to_string());
        cuts.push(format!(
            "{}{}",
            &source[..ends[at]],
            &source[ends[at + ends.len() / 10]..]
        ));
    }
    cuts
}

fn compare(cases: Vec<(String, String, Entry)>) {
    let program = program("parser.ebo");
    let mut failures = vec![];
    offline_calls(&program, |call| {
        for (name, source, entry) in &cases {
            let want = rust_answer(source, *entry);
            let got = ebo_answer(call, source, *entry);
            if want != got {
                let line = want
                    .lines()
                    .zip(got.lines())
                    .position(|(a, b)| a != b)
                    .unwrap_or(want.lines().count().min(got.lines().count()));
                let near = |s: &str| {
                    s.lines()
                        .skip(line.saturating_sub(3))
                        .take(6)
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                failures.push(format!(
                    "{name} differs at line {line}\nRust:\n{}\nEbo:\n{}",
                    near(&want),
                    near(&got)
                ));
            }
        }
    })
    .unwrap();
    assert!(
        failures.is_empty(),
        "{} of {} differ\n{}",
        failures.len(),
        cases.len(),
        failures[..failures.len().min(5)].join("\n\n")
    );
}

fn rust_format(source: &str) -> String {
    match ebo_syntax::format(&ebo_syntax::parse(source, Entry::Program)) {
        Ok(text) => text,
        Err(d) => format!("{} {}", d.code, d.message),
    }
}

fn formats_alike(cases: Vec<(String, String)>) {
    let program = program("format.ebo");
    let mut failures = vec![];
    offline_calls(&program, |call| {
        for (name, source) in &cases {
            let found = call(
                "formatted",
                vec![
                    Value::String(source.clone()),
                    Value::String("Program".into()),
                ],
            )
            .unwrap_or_else(|e| panic!("{e}\non {name}:\n{source}"));
            let got = if matches!(field(&found, "ok"), Value::Bool(true)) {
                text(field(&found, "text")).to_string()
            } else {
                format!(
                    "{} {}",
                    text(field(&found, "code")),
                    text(field(&found, "message"))
                )
            };
            let want = rust_format(source);
            if want != got {
                failures.push(format!(
                    "{name}\nSource:\n{source}\nRust:\n{want}\nEbo:\n{got}"
                ));
            }
        }
    })
    .unwrap();
    assert!(
        failures.is_empty(),
        "{} of {} differ\n{}",
        failures.len(),
        cases.len(),
        failures[..failures.len().min(3)].join("\n\n")
    );
}

/// Sources as written, and pushed onto one line or onto many, so that the
/// formatter has breaks to decide.
fn layouts(keep: impl Fn(&Path) -> bool) -> Vec<(String, String)> {
    let mut cases = vec![];
    for (path, source) in sources().into_iter().filter(|(p, _)| keep(p)) {
        let name = path.display().to_string();
        let tokens: Vec<String> = ebo_syntax::parse(&source, Entry::Program)
            .root()
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() != Kind::Space)
            .map(|t| {
                if t.kind() == Kind::Comment {
                    format!("{}\n", t.text())
                } else {
                    t.text().to_string()
                }
            })
            .collect();
        cases.push((format!("{name} joined"), tokens.join(" ")));
        cases.push((format!("{name} split"), tokens.join("\r\n")));
        cases.push((name, source));
    }
    cases
}

#[test]
fn short_sources_format_alike() {
    formats_alike(layouts(|p| p.metadata().is_ok_and(|m| m.len() < 600)));
}

/// Every source in three layouts. Takes several minutes.
#[test]
#[ignore]
fn repository_sources_format_alike() {
    formats_alike(layouts(|_| true));
}

#[test]
fn small_inputs_parse_alike() {
    let inputs = [
        "",
        "x = 1.",
        "x = f(y)::a.\nz = f(y) ::a.\nw = m# c\n::b.",
        "x = .\ny = 2.",
        "a: B { c d, e; f [g, <<( h i j )>>] }.",
        "f(x, x) = x.\nf = 2.",
        ":: = <urn:x:>.\nnamespace ex \"urn:y:\".",
        "q = << 1 + (2) >>.",
        "q = <<( a b c )>>.",
        "x = if { a => 1; b => 2; else => 3 }.",
        "x = if { a => 1; }.",
        "x = [y for y in ys for z in y if z].",
        "x = (a: 1, ...b).\ny = (1, a: 2).",
        "x = a::b::{c, d::{e}}.\ny = a::(f(1)).z = m::\"k\".",
        "pub { a, b }.\n{ c } = d.\n...e.\npub f(n: Int): Int = n.",
        "p = pattern(?a, ?a) { ?a b $c. }.",
        "shape S { a: B?; c: D = 1 }.\nt = shape { e: F* }.",
        "x = $c.",
        "x = 1 < 2 < 3.",
        "x = \"é\"@en ++ hex\"ff\" + base64\"x\n.",
        "x = { y = 1. y }.\nz = { pub a = 1. a }.",
        "graph g { _:a b c. }.",
        "import { a, b } from \"f\".\nimport \"g\" as h.",
        "x = ((((((((((((((((((((((((((((((((((((((((((((((((((1)))))))))))))))))))))))))))))))))))))))))))))))))).",
    ];
    let mut cases = vec![];
    for (i, source) in inputs.iter().enumerate() {
        for entry in [Entry::Program, Entry::Dataset, Entry::Expression] {
            cases.push((format!("input {i} as {entry:?}"), source.to_string(), entry));
        }
    }
    compare(cases);
}

fn repository(keep: impl Fn(&Path) -> bool) -> Vec<(String, String, Entry)> {
    let mut cases = vec![];
    for (path, source) in sources().into_iter().filter(|(p, _)| keep(p)) {
        cases.push((path.display().to_string(), source.clone(), Entry::Program));
        for (i, cut) in broken(&source).into_iter().enumerate() {
            cases.push((format!("{} cut {i}", path.display()), cut, Entry::Program));
        }
    }
    cases
}

#[test]
fn short_sources_parse_alike() {
    compare(repository(|p| p.metadata().is_ok_and(|m| m.len() < 600)));
}

/// Every source and its broken pieces. Takes a few minutes.
#[test]
#[ignore]
fn repository_sources_parse_alike() {
    compare(repository(|_| true));
}
