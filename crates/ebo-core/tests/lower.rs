use ebo_core::{Port, Profile, Request, prepare};
use ebo_runtime as _;
use ebo_syntax::{Entry, TextRange, parse};
use oxrdf::vocab::rdf;

const PROGRAM: &str = include_str!("../../../examples/review.ebo");

fn resolve(source: &str) -> Request {
    prepare(&parse(source, Entry::Program)).unwrap()
}

fn fragment(source: &str, range: TextRange) -> &str {
    &source[usize::from(range.start())..usize::from(range.end())]
}

#[test]
fn the_actual_review_request_retains_shared_slots_and_occurrence_ranges() {
    let req = resolve(PROGRAM);
    let snapshot = req.snapshot();
    assert_eq!(snapshot.profile.value, Profile::Subclass);
    assert_eq!(snapshot.resource.value, "./review.ttl");
    assert_eq!(
        fragment(PROGRAM, snapshot.resource.range),
        r#""./review.ttl""#
    );
    assert_eq!(fragment(PROGRAM, req.match_range), "match(ctx, works)");
    assert_eq!(fragment(PROGRAM, req.why_range), "why(rows, r: bo, w: b1)");
    let pattern = req.pattern();
    assert_eq!(pattern.variables(), ["?r", "?t", "?w"]);
    assert_eq!(pattern.names().collect::<Vec<_>>(), ["?r", "?w"]);
    let atoms = pattern.atoms();
    assert_eq!(atoms.len(), 5);
    assert_eq!(atoms[1].object.value, Port::Slot(1));
    assert_eq!(atoms[4].object.value, Port::Slot(1));
    assert_ne!(atoms[1].object.range, atoms[4].object.range);
    assert_eq!(atoms[2].predicate.value.as_str(), rdf::TYPE.as_str());
    assert_eq!(fragment(PROGRAM, atoms[2].predicate.range), ":");
    assert_eq!(fragment(PROGRAM, atoms[2].object.range), "Researcher");
    assert_eq!(req.selected()[0].as_str(), "https://example.org/review/bo");
}

#[test]
fn aliases_forward_references_headers_and_static_names() {
    let source = r#"
        :: = <urn:ex:>. org:: = <https://example.org/org>.
        rows = match(view, jobs). jobs = works. view = snapshot(source, infer: none).
        works = pattern(?z: org::Role, ?a) {
            ?z: A, org::B { ::p ?a, ::z }.
            ?z ::A org::B.
        }.
        source = load("a\u0020b.ttl"). z = view.
        why(rows, a: <urn:ex:a>, z: ::z).
    "#;
    let req = resolve(source);
    assert_eq!(req.snapshot().resource.value, "a b.ttl");
    assert_eq!(req.snapshot().profile.value, Profile::None);
    let p = req.pattern();
    assert_eq!(p.variables(), ["?a", "?z"]);
    assert_eq!(p.names().collect::<Vec<_>>(), ["?z", "?a"]);
    assert_eq!(req.selected()[0].as_str(), "urn:ex:z");
    assert_eq!(req.selected()[1].as_str(), "urn:ex:a");
    assert_eq!(
        p.columns()[0].hint.as_ref().unwrap().value.as_str(),
        "https://example.org/orgRole"
    );
    let predicates: Vec<_> = p
        .atoms()
        .iter()
        .map(|atom| atom.predicate.value.as_str())
        .collect();
    assert_eq!(
        predicates,
        [
            rdf::TYPE.as_str(),
            rdf::TYPE.as_str(),
            "urn:ex:p",
            "urn:ex:p",
            "urn:ex:A"
        ]
    );
}

#[test]
fn unsupported_or_ambiguous_programs_fail_during_preflight() {
    for (from, to, code) in [
        ("subclass", "other", "R003"),
        ("infer:", "rules:", "R003"),
        ("r: bo", "x: bo", "R003"),
        ("r: bo", "r: bo, r: bo", "R003"),
        ("r: bo", "r: load(bo)", "R002"),
        (", w: b1", "", "R003"),
        ("match(ctx, works)", "match(works, ctx)", "R003"),
        ("match(ctx, works)", "match(rows, works)", "R004"),
        ("match(ctx, works)", "match(ctx, missing)", "R004"),
        ("why(rows", "unknown(rows", "R003"),
        ("rows =", "other = unsupported(ctx). rows =", "R001"),
        ("rows =", "bo = ctx. rows =", "R002"),
        ("rows =", "load = ctx. rows =", "R004"),
        ("?r, ?w", "?r, ?w, ?absent", "R005"),
        ("author ?r", "author $r", "R002"),
        ("author ?r", "?p ?r", "R002"),
        ("?r: Researcher.", "?r: Researcher. ?r == ?r.", "R001"),
        ("?r: Researcher.", "?r: bad::Researcher.", "R002"),
        ("?r: Researcher.", "?r: a::b::Researcher.", "R001"),
        ("q {", "q { extra \"abc\"; ", "R002"),
        (
            ":: = <https://example.org/review/>.",
            "namespace \"https://example.org/review/\".",
            "R001",
        ),
        ("works =", "works(t) =", "R001"),
        ("works =", "works: Thing =", "R001"),
        (
            "rows =",
            "rows = why(match(ctx, works), r: bo, w: b1). more =",
            "R003",
        ),
        ("rows =", "extra = import(\"unread\"). rows =", "R001"),
    ] {
        let source = PROGRAM.replace(from, to);
        let diagnostic = prepare(&parse(&source, Entry::Program)).unwrap_err();
        assert_eq!(diagnostic.code, code, "{to:?} {diagnostic:?}");
        assert!(!fragment(&source, diagnostic.range).is_empty());
    }
    for entry in [Entry::Dataset, Entry::Expression] {
        let src = if entry == Entry::Dataset {
            "a: B."
        } else {
            "why(x)"
        };
        assert_eq!(prepare(&parse(src, entry)).unwrap_err().code, "R001");
    }
    assert_eq!(
        prepare(&parse("a = .", Entry::Program)).unwrap_err().code,
        "S001"
    );
}

#[test]
fn a_long_forward_alias_chain_has_the_same_meaning_as_a_direct_reference() {
    let mut source: String = (0..1000).map(|i| format!("p{i} = p{}.\n", i + 1)).collect();
    source.push_str("p1000 = works.\n");
    source.push_str(&PROGRAM.replace("match(ctx, works)", "match(ctx, p0)"));
    assert_eq!(resolve(&source).pattern().atoms().len(), 5);
    let cycle = source.replace("p1000 = works.", "p1000 = p0.");
    let diagnostic = prepare(&parse(&cycle, Entry::Program)).unwrap_err();
    assert_eq!(diagnostic.code, "R004");
    assert_eq!(fragment(&cycle, diagnostic.range), "p0");
}

#[test]
fn implicit_review_uses_logical_source() {
    let input = PROGRAM.replace(":: = <https://example.org/review/>.", "");
    let parsed = parse(&input, Entry::Program);
    let request = ebo_core::prepare_at(&parsed, "https://example.org/review.ebo#section").unwrap();
    assert_eq!(
        request.selected()[0].as_str(),
        "https://example.org/review.ebo#bo"
    );
}
