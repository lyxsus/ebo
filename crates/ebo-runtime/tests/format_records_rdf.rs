use ebo_data::Dataset;
use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, Parse, parse};

fn lossless(source: &str, entry: Entry) -> Parse {
    let tree = parse(source, entry);
    assert!(
        tree.diagnostics.is_empty(),
        "{source}: {:?}",
        tree.diagnostics
    );
    assert_eq!(tree.root().to_string(), source);
    tree
}

fn check(source: &str, expected: &str, entry: Entry) -> [Parse; 2] {
    let before = lossless(source, entry);
    let output = format(&before).unwrap();
    assert_eq!(output, expected);
    let after = lossless(&output, entry);
    assert_eq!(format(&after).unwrap(), output);
    [before, after]
}

#[test]
fn short_records_compact_without_changing_products_or_call_arguments() {
    let source = r#"point=(1,2). single=(target). config=(
outer:(inner:3),
retry:2
). result=send(target,mode:"fast",retry:2)."#;
    let expected = r#"point = (1, 2).
single = (target).
config = (outer: (inner: 3), retry: 2).
result = send(target, mode: "fast", retry: 2).
"#;
    for tree in check(source, expected, Entry::Program) {
        for (kind, count) in [(Kind::Tuple, 1), (Kind::Group, 1), (Kind::Record, 2)] {
            assert_eq!(
                tree.root()
                    .descendants()
                    .filter(|n| n.kind() == kind)
                    .count(),
                count,
                "{kind:?}"
            );
        }
        let call = tree
            .root()
            .descendants()
            .find(|n| n.kind() == Kind::Call)
            .unwrap();
        assert_eq!(
            call.children()
                .filter(|n| n.kind() == Kind::NamedArgument)
                .count(),
            2
        );
    }
}

#[test]
fn graph_literal_keeps_facts_on_separate_lines() {
    // This literal is self-contained, so its body can be lowered as a dataset.
    let body = |tree: &Parse| {
        let graph = tree
            .root()
            .descendants()
            .find(|n| n.kind() == Kind::Graph)
            .unwrap();
        let block = graph
            .children()
            .find(|n| n.kind() == Kind::GraphBody)
            .unwrap()
            .to_string();
        // Parse both layouts as the same resource so bare names resolve to the same IRIs.
        let source = block
            .trim()
            .strip_prefix('{')
            .unwrap()
            .strip_suffix('}')
            .unwrap();
        Dataset::from_parse_at(&lossless(source, Entry::Dataset), "urn:format:literal").unwrap()
    };
    let [before, after] = check(
        "g=graph {a {p b,c;q d}.b q c.}.",
        "g = graph {\n    a { p b, c; q d }.\n    b q c.\n}.\n",
        Entry::Program,
    )
    .map(|tree| body(&tree));
    assert_eq!(before.triple_count(), 4);
    assert!(before.is_isomorphic_to(&after));
}

#[test]
fn distinct_named_graphs_preserve_collections_anonymous_nodes_and_quoted_triples() {
    let source = r#"::=<urn:format:>. graph <urn:format:one>{a {p b,c;q d}. nested {p [1,2];q <<(a p b)>>}.}. graph <urn:format:two>{a {p {inner {q "v"}}}.}."#;
    let expected = r#":: = <urn:format:>.

graph <urn:format:one> {
    a { p b, c; q d }.
    nested { p [1, 2]; q <<(a p b)>> }.
}.

graph <urn:format:two> {
    a { p { inner { q "v" } } }.
}.
"#;
    let [before, after] =
        check(source, expected, Entry::Dataset).map(|tree| Dataset::from_parse(&tree).unwrap());
    assert_eq!(before.named_graphs().len(), 2);
    assert_eq!(before.triple_count(), 12);
    assert!(before.is_isomorphic_to(&after));
}
