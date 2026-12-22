use ebo_syntax::{
    Entry::{self, *},
    Kind, Node,
    ast::Pattern,
    parse,
};
use std::{fs, path::Path};

fn check(src: &str, entry: Entry, valid: bool) -> Node {
    let parsed = parse(src, entry);
    assert_eq!(parsed.root().to_string(), src);
    assert_eq!(
        parsed.diagnostics.is_empty(),
        valid,
        "{src:?} {entry:?} {:?}",
        parsed.diagnostics
    );
    parsed.root()
}

#[test]
fn examples_round_trip_including_errors() {
    fn visit(dir: &Path) {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                visit(&path)
            } else if path.extension().is_some_and(|ext| ext == "ebo") {
                let valid = !path.parent().unwrap().ends_with("invalid");
                check(&fs::read_to_string(path).unwrap(), Program, valid);
            }
        }
    }
    visit(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples"));
}

#[test]
fn syntax_corpus() {
    for line in include_str!("../../../syntax-cases.tsv").lines() {
        let (label, src) = line.split_once('\t').unwrap();
        check(src, Program, true);
        check(src, Dataset, !label.contains("pattern"));
    }
}

#[test]
fn source_ranges_and_typed_views() {
    let src = "# 😀\r\nabout(t) = pattern(?r: Researcher, ?w) { ?w { author ?r; topic $t }. }.\r\n";
    let root = check(src, Program, true);
    let pattern = root.descendants().find_map(Pattern::cast).unwrap();
    let outputs = pattern
        .outputs()
        .map(|o| {
            let range = o.syntax().text_range();
            &src[usize::from(range.start())..usize::from(range.end())]
        })
        .collect::<Vec<_>>();
    assert_eq!(outputs, ["?r: Researcher", "?w"]);
}

#[test]
fn operator_shapes() {
    for (src, child) in [
        ("A | B & C", "B & C"),
        ("-2^3^4", "2^3^4"),
        ("2^3^4", "3^4"),
        ("a-b-c", "a-b"),
        ("A @ B @ x", "A @ B"),
        ("A -> B -> C", "B -> C"),
        ("a & b == c", "b == c"),
        ("x in 1..4", "1..4"),
    ] {
        let root = check(src, Expression, true);
        let top = root.first_child().unwrap();
        assert!(
            top.children()
                .any(|n| n.kind() == Kind::Binary && n.to_string() == child),
            "{top:#?}"
        );
    }
    for src in [
        "a < b < c",
        "a in b == c",
        "1..2..3",
        "x =>",
        "$escape",
        "a => x + y.",
    ] {
        check(src, Expression, false);
    }
}

#[test]
fn lexical_boundaries_and_modes() {
    for src in [
        "a ::b ::c.",
        "::bo: ::Person.",
        "org :: = <urn:org:>.",
        "graph _:g { a p <<(a b <<(c d e)>>)>>. }.",
        r#"x { y "ab"@en--rtl; z "01"^^xsd::int }."#,
    ] {
        check(src, Dataset, true);
        check(src, Program, true);
    }
    for src in [
        "a::b::c.",
        "ns::(key).",
        "::.",
        r#"m = import("./absent.ebo")."#,
        "x: T = bo.",
        "x => x.",
    ] {
        check(src, Program, true);
        check(src, Dataset, false);
    }
    for src in [
        "a:::b.",
        r#"bo { x "\q" }."#,
        "org::name = v.",
        "x = graph { a p ?x. }.",
        "bo Researcher { p v }.",
        "p = pattern(?x,?x) {}.",
        "f(x)(x: T) = x.",
        "org:: = <urn:org:>. org = 1.",
        "f(?x) = 9.",
        "bo { x v y w }.",
    ] {
        check(src, Program, false);
    }
}

#[test]
fn recovery_and_depth_limit() {
    let root = check(
        "bad = . good = 42. ?x = . stillHere = 1. # end",
        Program,
        false,
    );
    let kinds = root.children().map(|n| n.kind()).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [Kind::Error, Kind::Definition, Kind::Error, Kind::Definition]
    );
    let deep = format!("{}x{}", "(".repeat(1000), ")".repeat(1000));
    check(&deep, Expression, false);
    for src in [
        "# eof",
        "x = \"\\",
        "⛔",
        "pattern(",
        "x + # eof",
        "bo { bad \"oops\n",
    ]
    .iter()
    {
        check(src, Expression, false);
    }
}

#[test]
fn incomplete_definitions_do_not_reserve_a_name() {
    let parsed = parse("x = . x = 2. x = 3.", Program);
    assert_eq!(
        parsed
            .diagnostics
            .iter()
            .map(|d| d.code)
            .collect::<Vec<_>>(),
        ["S001", "S002"]
    );
    assert_eq!(usize::from(parsed.diagnostics[1].range.start()), 13);
}
#[test]
fn shared_scope_cases_and_formatting() {
    for row in include_str!("../../../scope-cases.tsv").lines() {
        let (mode, source) = row.split_once('\t').unwrap();
        check(source, Program, mode != "no");
        check(source, Dataset, mode == "data");
        if mode != "no" {
            let output = ebo_syntax::format(&parse(source, Program))
                .unwrap_or_else(|e| panic!("{source}: {e:?}"));
            assert_eq!(
                ebo_syntax::format(&parse(&output, Program)).unwrap(),
                output,
                "{source}"
            );
        }
    }
}
