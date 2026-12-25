//! The parser and formatter written in Ebo, in `ebo-runtime/src/lang`. Every Ebo
//! source in the repository is an input, and so are pieces of them, which
//! exercise error recovery.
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

/// The saved trees start the parser, and spare the other programs that ship
/// with Ebo from being parsed at each start. The parser rebuilds each of them
/// from its source, byte for byte. After a change to one of these sources, run
/// this with `EBO_BOOT=write` to save the new trees.
#[test]
fn the_parser_rebuilds_the_trees_it_starts_from() {
    let dir = root().join("crates/ebo-runtime/src");
    for path in [
        "lang/lexer",
        "lang/parser",
        "lang/format",
        "lang/package",
        "lang/calls",
        "lang/names",
        "lang/lock",
        "lang/sources",
        "lang/project",
        "lang/resolve",
        "lang/packages",
        "lang/editor",
        "lang/print",
        "lang/report",
        "lang/grants",
        "lang/io",
        "lang/steps",
        "lang/actors",
        "lang/limit",
        "lang/stream",
        "lang/session",
        "lang/model",
        "lang/play",
        "lang/plan",
        "lang/skill",
        "lang/database",
        "lang/why",
        "lang/apply",
        "lang/inspect",
        "lang/reflect",
        "lang/parallel",
        "lang/discover",
        "lang/synthesize",
        "lang/trace",
        "lang/tools",
        "lang/commands",
        "lang/neural",
        "lang/generate",
        "lang/choices",
        "lang/cluster",
        "lang/http",
        "lang/db",
        "lang/functions",
        "lang/revisions",
        "lang/maintain",
        "lang/process",
        "lang/state",
        "lang/sparql",
        "validation/shacl",
        "reason/rules",
    ] {
        let name = path.rsplit('/').next().unwrap();
        let source = std::fs::read_to_string(dir.join(format!("{path}.ebo"))).unwrap();
        let built = ebo_syntax::parse(&source, Entry::Program);
        assert!(built.diagnostics.is_empty(), "{:?}", built.diagnostics);
        let bytes = ebo_syntax::image::encode(&built);
        let file = dir.join(format!("lang/boot/{name}.tree"));
        if std::env::var("EBO_BOOT").is_ok_and(|v| v == "write") {
            std::fs::write(&file, &bytes).unwrap();
        }
        assert!(
            std::fs::read(&file).unwrap() == bytes,
            "{name}.tree is out of date. Run this test with EBO_BOOT=write"
        );
        // Ebo trusts the names in a saved tree, so they are checked here.
        let program =
            ebo_modules::Program::link(ebo_modules::Source::new(name, &source), |_, path| {
                let library = path.strip_prefix("src::").ok_or("not a shipped source")?;
                let text = std::fs::read_to_string(dir.join(format!("lang/{library}.ebo")))
                    .map_err(|e| e.to_string())?;
                Ok(ebo_modules::Source::new(library, text))
            })
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        // The tools that run at each start also have their code saved.
        let file = file.with_extension("code");
        if !file.exists() {
            continue;
        }
        let code = ebo_runtime::lang::prepared(&program)
            .unwrap_or_else(|| panic!("{name} has code that cannot be saved"));
        if std::env::var("EBO_BOOT").is_ok_and(|v| v == "write") {
            std::fs::write(&file, &code).unwrap();
        }
        assert!(
            std::fs::read(&file).unwrap() == code,
            "{name}.code is out of date. Run this test with EBO_BOOT=write"
        );
    }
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

/// Parsing keeps every byte, broken or not, and the parser never gives up.
fn keeps_the_text(cases: Vec<(String, String)>) {
    for (name, source) in cases {
        let parsed = ebo_syntax::parse(&source, Entry::Program);
        assert_eq!(parsed.root().to_string(), source, "{name}");
        for d in &parsed.diagnostics {
            assert!(!d.message.starts_with("cannot parse"), "{name}: {d:?}");
        }
    }
}

fn pieces(keep: impl Fn(&Path) -> bool) -> Vec<(String, String)> {
    let mut cases = vec![];
    for (path, source) in sources().into_iter().filter(|(p, _)| keep(p)) {
        for (i, cut) in broken(&source).into_iter().enumerate() {
            cases.push((format!("{} cut {i}", path.display()), cut));
        }
        cases.push((path.display().to_string(), source));
    }
    cases
}

#[test]
#[cfg_attr(debug_assertions, ignore = "slow without optimizations")]
fn short_sources_keep_their_text() {
    keeps_the_text(pieces(|p| p.metadata().is_ok_and(|m| m.len() < 600)));
}

/// Every source and its broken pieces. Takes a few minutes.
#[test]
#[ignore]
fn repository_sources_keep_their_text() {
    keeps_the_text(pieces(|_| true));
}
