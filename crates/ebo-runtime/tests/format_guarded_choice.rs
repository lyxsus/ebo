use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, parse};

#[test]
fn lossless_ordered_choice_has_the_same_three_child_contract() {
    let source = "when { x < 1: 10; ready: 20; otherwise: 30; }";
    let parsed = parse(source, Entry::Expression);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.root().to_string(), source);
    let choice = parsed.root().first_child().unwrap();
    assert_eq!(choice.kind(), Kind::Choice);
    let children: Vec<_> = choice.children().collect();
    assert_eq!(children.len(), 3);
    assert_eq!(children[0].to_string(), "x < 1");
    assert_eq!(children[2].kind(), Kind::Choice);
    assert_eq!(children[2].children().count(), 3);
    assert_eq!(children[2].children().last().unwrap().to_string(), "30");
    assert_eq!(usize::from(choice.text_range().start()), 0);
    assert_eq!(usize::from(choice.text_range().end()), source.len());
}

#[test]
fn formatter_preserves_guarded_syntax_and_nested_expression() {
    let source = "f(x)=when{x<1:1; x==1:when{true:2; otherwise:3;};otherwise:4;}.";
    let parsed = parse(source, Entry::Program);
    let expected = "f(x) = when {\n    x < 1: 1;\n    x == 1: when {\n        true: 2;\n        otherwise: 3;\n    };\n    otherwise: 4;\n}.\n";
    let formatted = format(&parsed).unwrap();
    assert_eq!(formatted, expected);
    assert_eq!(format(&parse(&formatted, Entry::Program)).unwrap(), formatted);
}

#[test]
fn wrapped_guarded_arm_and_comments_remain_readable() {
    let source = "f(x) = when { # first guard\n x < 1: \"a claim needs an IRI subject, an IRI predicate and an IRI or literal object and a verified observation\"; otherwise: \"ok\"; }.";
    let formatted = format(&parse(source, Entry::Program)).unwrap();
    assert!(formatted.contains("x < 1:\n        \"a claim"));
    assert!(formatted.contains("# first guard"));
    assert_eq!(format(&parse(&formatted, Entry::Program)).unwrap(), formatted);
}

#[test]
fn one_final_fallback_is_required_and_errors_are_spanned() {
    for source in [
        "when { true: 1 }",
        "when { true: 1; }",
        "when { otherwise: 1; }",
        "when { true: 1; otherwise: 2; otherwise: 3; }",
        "when { false: 1; otherwise: 2; true: 3; }",
        "when { true => 1; otherwise: 2; }",
        "when { true: 1; else => 2; }",
        "when { true: ; otherwise: 2; }",
    ] {
        let parsed = parse(source, Entry::Expression);
        assert!(!parsed.diagnostics.is_empty(), "{source}");
        for diagnostic in &parsed.diagnostics {
            assert!(usize::from(diagnostic.range.end()) <= source.len());
        }
    }
}

#[test]
fn contextual_names_and_existing_if_are_unchanged() {
    for (source, entry) in [
        ("when = 2. otherwise = when + 1.", Entry::Program),
        ("when { likes tea }.", Entry::Dataset),
        ("when { likes tea }.", Entry::Program),
        ("if { true => 1; else => 2 }", Entry::Expression),
        ("if(true, 1, 2)", Entry::Expression),
        ("[when { x > 0: x; otherwise: 0 } for x in xs]", Entry::Expression),
        ("f((when { true: 1; otherwise: 2 }) + 1)", Entry::Expression),
        ("<<when { true: 1; otherwise: 2 }>>", Entry::Expression),
    ] {
        let parsed = parse(source, entry);
        assert!(parsed.diagnostics.is_empty(), "{source}: {:?}", parsed.diagnostics);
        assert!(format(&parsed).is_ok(), "{source}");
    }
}
