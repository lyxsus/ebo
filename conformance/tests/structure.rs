//! Check what lowering can safely read from the real frontend.
use ebo_runtime as _;
use ebo_syntax::{
    Entry, Kind, Node,
    ast::{Fact, Field, Pattern, Reference},
    parse,
};

fn pattern(source: &str) -> Pattern {
    let file = parse(source, Entry::Program);
    assert!(file.diagnostics.is_empty(), "{:?}", file.diagnostics);
    let mut found = file.root().descendants().filter_map(Pattern::cast);
    let only = found.next().unwrap();
    assert!(found.next().is_none());
    only
}

fn has_colon(node: &Node) -> bool {
    node.children_with_tokens().any(|e| e.kind() == Kind::Colon)
}

#[test]
fn review_has_ordered_outputs_three_body_variables_and_five_conditions() {
    let example = include_str!("../../examples/review.ebo");
    for private in ["?t", "?თემა"] {
        let source = example.replace("?t", private);
        let p = pattern(&source);
        let columns: Vec<_> = p.outputs().map(|o| o.syntax().to_string()).collect();
        assert_eq!(columns, ["?r", "?w"]);
        let occurrences: Vec<_> = p
            .syntax()
            .descendants()
            .filter_map(Reference::cast)
            .map(|r| r.syntax().first_token().unwrap())
            .filter(|t| t.kind() == Kind::Var)
            .map(|t| t.to_string())
            .collect();
        assert_eq!(occurrences, ["?r", private, "?r", "?w", "?r", private]);
        let fields = p.syntax().descendants().filter_map(Field::cast);
        assert_eq!(fields.count(), 4);
        let headers: Vec<_> = p
            .syntax()
            .children()
            .filter_map(Fact::cast)
            .filter(|fact| has_colon(fact.syntax()))
            .collect();
        assert_eq!(headers.len(), 1);
        let span = headers[0].syntax().text_range();
        assert_eq!(
            &source[usize::from(span.start())..usize::from(span.end())],
            "?r: Researcher"
        );
    }
}

#[test]
fn the_hint_header_and_qualified_predicate_are_structurally_distinct() {
    let p = pattern("pattern(?x: Researcher) { ?x: A, B. ?x A B. ?x ::A ::B. ?x: ::A. }.");
    let output = p.outputs().next().unwrap();
    assert!(
        output
            .syntax()
            .children()
            .any(|n| n.kind() == Kind::Annotation)
    );
    let forms: Vec<_> = p
        .syntax()
        .children()
        .filter_map(Fact::cast)
        .map(|fact| {
            let node = fact.syntax();
            (
                has_colon(node),
                node.children().filter_map(Reference::cast).count(),
            )
        })
        .collect();
    assert_eq!(forms, [(true, 3), (false, 3), (false, 3), (true, 2)]);
}
