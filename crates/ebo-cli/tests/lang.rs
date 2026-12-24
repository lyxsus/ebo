//! The language tools written in Ebo, in `ebo-runtime/src/lang`, agree with
//! the Rust parser that loads programs. Every Ebo source in the repository is an input, and
//! so are pieces of them, which exercise error recovery.
use ebo_syntax::{Entry, Kind};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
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

/// The same tree, spaces and comments included, and the same failures.
fn compare(cases: Vec<(String, String, Entry)>) {
    let mut failures = vec![];
    ebo_runtime::lang::with_parser(|parse| {
        for (name, source, entry) in &cases {
            let want = ebo_syntax::parse(source, *entry);
            let got = parse(source, *entry).unwrap_or_else(|e| panic!("{e}\non {name}:\n{source}"));
            let starts = |p: &ebo_syntax::Parse| {
                p.diagnostics
                    .iter()
                    .map(|d| (d.code, d.range.start(), d.message.clone()))
                    .collect::<Vec<_>>()
            };
            if want.root().green() != got.root().green() || starts(&want) != starts(&got) {
                let (a, b) = (format!("{:#?}", want.root()), format!("{:#?}", got.root()));
                let at = a
                    .lines()
                    .zip(b.lines())
                    .position(|(x, y)| x != y)
                    .unwrap_or(0);
                let near = |s: &str| {
                    s.lines()
                        .skip(at.saturating_sub(4))
                        .take(9)
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                failures.push(format!(
                    "{name}\nRust line {at}:\n{}\n{:?}\nEbo:\n{}\n{:?}",
                    near(&a),
                    starts(&want),
                    near(&b),
                    starts(&got)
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
        failures[..failures.len().min(2)].join("\n\n")
    );
}

/// The saved trees start the parser. It rebuilds each of them from its source,
/// byte for byte. After a change to the lexer or the parser, run this with
/// `EBO_BOOT=write` to save the new ones.
#[test]
fn the_parser_rebuilds_the_trees_it_starts_from() {
    let dir = root().join("crates/ebo-runtime/src/lang");
    ebo_runtime::lang::with_parser(|parse| {
        for name in ["lexer", "parser"] {
            let source = std::fs::read_to_string(dir.join(format!("{name}.ebo"))).unwrap();
            let built = parse(&source, Entry::Program).unwrap();
            assert!(built.diagnostics.is_empty(), "{:?}", built.diagnostics);
            let bytes = ebo_syntax::image::encode(&built);
            let file = dir.join(format!("boot/{name}.tree"));
            if std::env::var("EBO_BOOT").is_ok_and(|v| v == "write") {
                std::fs::write(&file, &bytes).unwrap();
            }
            assert!(
                std::fs::read(&file).unwrap() == bytes,
                "{name}.tree is out of date. Run this test with EBO_BOOT=write"
            );
        }
    })
    .unwrap();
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

/// The formatter is written in Ebo too. Whatever the layout of a source, it
/// gives text that it leaves unchanged.
fn formats_stably(cases: Vec<(String, String)>) {
    for (name, source) in cases {
        let parsed = ebo_syntax::parse(&source, Entry::Program);
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        let once = ebo_runtime::lang::format(&parsed).unwrap_or_else(|d| panic!("{name} {d:?}"));
        let twice = ebo_runtime::lang::format(&ebo_syntax::parse(&once, Entry::Program))
            .unwrap_or_else(|d| panic!("{name} {d:?}"));
        assert_eq!(once, twice, "{name}");
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "slow without optimizations")]
fn short_sources_format_stably() {
    formats_stably(layouts(|p| p.metadata().is_ok_and(|m| m.len() < 600)));
}

/// Every source in three layouts. Takes several minutes.
#[test]
#[ignore]
fn repository_sources_format_stably() {
    formats_stably(layouts(|_| true));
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
#[cfg_attr(debug_assertions, ignore = "slow without optimizations")]
fn short_sources_parse_alike() {
    compare(repository(|p| p.metadata().is_ok_and(|m| m.len() < 600)));
}

/// Every source and its broken pieces. Takes a few minutes.
#[test]
#[ignore]
fn repository_sources_parse_alike() {
    compare(repository(|_| true));
}
