use ebo_core::prepare;
use ebo_runtime as _;
use ebo_syntax::{Entry, parse};

#[test]
fn continued_resource_request_and_quoted_vocabulary_resolve_exact_names() {
    let source = include_str!("../../../examples/review.ebo");
    let continued = source.replace("./review.ttl", "./rev\\\n    iew.ttl");
    assert_ne!(continued, source);
    let request = prepare(&parse(&continued, Entry::Program)).unwrap();
    assert_eq!(request.snapshot().resource.value, "./review.ttl");
    let mut vocabularies = ebo_core::Vocabularies::default();
    let parsed = parse("namespace \"urn:long\\\n    :\".", Entry::Dataset);
    assert!(parsed.diagnostics.is_empty());
    vocabularies
        .declare(&parsed.root().first_child().unwrap())
        .unwrap();
    let term = parse("A p B.", Entry::Dataset)
        .root()
        .first_child()
        .unwrap()
        .first_child()
        .unwrap();
    assert_eq!(
        vocabularies.resolve(&term).unwrap().value.as_str(),
        "urn:long:A"
    );
}
