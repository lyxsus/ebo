use ebo_runtime::lang::format;
use ebo_syntax::{
    Entry::{self, *},
    Kind, parse,
};

fn checked(source: &str, entry: Entry) -> String {
    let tree = parse(source, entry);
    let output = format(&tree).unwrap_or_else(|d| panic!("{source:?} ({entry:?}) {d:?}"));
    let after = parse(&output, entry);
    let comments = |p: &ebo_syntax::Parse| {
        p.root()
            .descendants_with_tokens()
            .filter(|t| t.kind() == Kind::Comment)
            .map(|t| t.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(comments(&tree), comments(&after));
    assert_eq!(format(&after).unwrap(), output, "{source:?}");
    output
}

#[test]
fn preserve_comments_and_lexical_boundaries() {
    let source = "   # lead\r\n::=<urn:x:>.# vocabulary\r\n\r\n\
        graph _:g{a ::p ::o.# statement\r\n\
        b : ::C{n - 01; # sign\r\n\
        link <<(a ::p ::o)>>;label \"a#b\"@ar--rtl;values [2,3,2]} .}.# end";
    let expected = [
        "# lead",
        ":: = <urn:x:>. # vocabulary",
        "",
        "graph _:g {",
        "    a ::p ::o. # statement",
        "    b: ::C {",
        "        n -01; # sign",
        "        link <<(a ::p ::o)>>;",
        "        label \"a#b\"@ar--rtl;",
        "        values [2, 3, 2]",
        "    }.",
        "}. # end",
        "",
    ]
    .join("\r\n");
    assert_eq!(checked(source, Dataset), expected);
    assert_eq!(checked(source, Program), expected);
}

#[test]
fn declarations_lookups_operators_and_comments_in_groups() {
    for (source, expected) in [
        (
            "org :: =<urn:o:>.a:org::Role.",
            "org:: = <urn:o:>.\na: org::Role.\n",
        ),
        ("f (x:T) =ns :: (x)( 1, 2 ).", "f(x: T) = ns::(x)(1, 2).\n"),
        (
            "x={ name :String ?;role: Role+}.",
            "x = { name: String?; role: Role+ }.\n",
        ),
        ("x=\"abc\" @ y.", "x = \"abc\" @ y.\n"),
        ("a p \"abc\" ^^ ::type.", "a p \"abc\"^^::type.\n"),
        (
            "a {p {};q []}.graph g{ }.",
            "a { p {}; q [] }.\n\ngraph g {}.\n",
        ),
        (
            "x=f(pattern(?x){?x:A.}).",
            "x = f(\n    pattern(?x) {\n        ?x: A.\n    }\n).\n",
        ),
        (
            "x=[a,# order\n b,c].",
            "x = [\n    a, # order\n    b,\n    c\n].\n",
        ),
        ("# only  ", "# only  \n"),
        (" \n ", ""),
    ] {
        assert_eq!(checked(source, Program), expected);
    }
    assert_eq!(
        checked(" -2 ^ 3 + 4* (5- 1)", Expression),
        "-2 ^ 3 + 4 * (5 - 1)\n"
    );
}

#[test]
fn syntax_corpus_and_main_examples_are_stable() {
    for line in include_str!("../../../syntax-cases.tsv").lines() {
        let (label, source) = line.split_once('\t').unwrap();
        checked(source, Program);
        if !label.contains("pattern") {
            checked(source, Dataset);
        }
    }
    for (src, entry) in [
        (include_str!("../../../examples/review.ebo"), Program),
        (include_str!("../../../examples/data.ebo"), Dataset),
    ] {
        assert_eq!(checked(src, entry), src);
    }
}

#[test]
fn invalid_source_returns_the_original_diagnostic() {
    let parsed = parse("graph g { a p . }.", Dataset);
    assert_eq!(format(&parsed).unwrap_err(), parsed.diagnostics[0]);
}

#[test]
fn a_choice_puts_each_arm_on_its_own_line() {
    let long = "a claim needs an IRI subject, an IRI predicate and an IRI or literal object";
    let source = format!(
        "f(x) = if {{ x < 1 => \"low\"; bad(x::claims, valid) => \"{long}\"; else => {{ y = 2. y }} }}."
    );
    assert_eq!(
        checked(&source, Entry::Program),
        format!(
            "f(x) = if {{
    x < 1 => \"low\";
    bad(x::claims, valid) =>
        \"{long}\";
    else => {{
        y = 2.
        y
    }}
}}.
"
        )
    );
}

#[test]
fn top_level_blocks_breathe_without_detaching_comments() {
    let source = "...std::prelude.\n...std::collections.\n:: = <urn:x:>.\nshape A { a: Int; b: String }.\n# The next shape\nshape B { value: Int }. # trailing note\nfirst(x) = { a = x. a + 1 }.\nsecond(x) = x * 2.\nscalar = 1.\nother = 2.";
    let expected = [
        "...std::prelude.",
        "...std::collections.",
        ":: = <urn:x:>.",
        "",
        "shape A { a: Int; b: String }.",
        "",
        "# The next shape",
        "shape B { value: Int }. # trailing note",
        "",
        "first(x) = {",
        "    a = x.",
        "    a + 1",
        "}.",
        "",
        "second(x) = x * 2.",
        "",
        "scalar = 1.",
        "other = 2.",
        "",
    ]
    .join("\n");
    assert_eq!(checked(source, Program), expected);
    assert_eq!(
        checked(&source.replace('\n', "\r\n"), Program),
        expected.replace('\n', "\r\n")
    );
}

#[test]
fn shared_scope_cases_format_the_same_twice() {
    for row in include_str!("../../../scope-cases.tsv").lines() {
        let (mode, source) = row.split_once('\t').unwrap();
        if mode != "no" {
            checked(source, Program);
        }
    }
}

#[test]
fn public_functions_start_their_own_paragraph() {
    let source = "private(x) = { y = x. y }.\npub query(x) = require(x, { y = x. y }).\npub queryInput(x) = query(x).\n# Public helper\npub helper(x) = queryInput(x). # trailing\npub answer = 1.\npub other = 2.";
    let expected = [
        "private(x) = {",
        "    y = x.",
        "    y",
        "}.",
        "",
        "pub query(x) = require(",
        "    x,",
        "    {",
        "        y = x.",
        "        y",
        "    }",
        ").",
        "",
        "pub queryInput(x) = query(x).",
        "",
        "# Public helper",
        "pub helper(x) = queryInput(x). # trailing",
        "",
        "pub answer = 1.",
        "pub other = 2.",
        "",
    ]
    .join("\n");
    assert_eq!(checked(source, Program), expected);
    assert_eq!(
        checked(&source.replace('\n', "\r\n"), Program),
        expected.replace('\n', "\r\n")
    );
}
