use ebo_data::{Dataset, Graph};
use ebo_runtime as _;
use ebo_syntax::{Entry, parse};
use oxrdf::{
    BaseDirection, GraphName, Literal, NamedNode, NamedOrBlankNode, Term, TermRef, Triple,
    vocab::{rdf, xsd},
};

const DATA: &str = include_str!("../../../examples/data.ebo");
const IDENTITY: &str = include_str!("../../../examples/data/identity.ebo");
const SOURCES: &str = include_str!("../../../examples/data/sources.ebo");
const ITINERARY: &str = include_str!("../../../examples/data/itinerary.ebo");

fn review(name: &str) -> NamedNode {
    NamedNode::new(format!("https://example.org/review/{name}")).unwrap()
}

fn graph<'a>(dataset: &'a Dataset, name: &str) -> &'a Graph {
    dataset.graph(&review(name).into()).unwrap()
}

fn object(
    graph: &Graph,
    subject: impl Into<NamedOrBlankNode>,
    predicate: impl Into<NamedNode>,
) -> TermRef<'_> {
    let (s, p) = (subject.into(), predicate.into());
    let mut matches = graph
        .triples()
        .filter(|t| t.subject == s.as_ref() && t.predicate == p.as_ref());
    let value = matches.next().unwrap().object;
    assert!(matches.next().is_none());
    value
}

fn list<'a>(graph: &'a Graph, mut head: TermRef<'a>) -> Vec<TermRef<'a>> {
    let mut items = Vec::new();
    while let TermRef::BlankNode(cell) = head {
        assert!(items.len() < graph.triples().len(), "cyclic list");
        items.push(object(graph, cell, rdf::FIRST));
        head = object(graph, cell, rdf::REST);
    }
    assert_eq!(head, TermRef::from(rdf::NIL));
    items
}

#[test]
fn main_example_preserves_all_three_graphs_and_six_blanks() {
    let dataset = Dataset::parse(DATA).unwrap();
    assert_eq!(dataset.triple_count(), 27);
    assert_eq!(dataset.blank_count(), 6);
    assert_eq!(dataset.named_graphs().len(), 2);
    assert_eq!(graph(&dataset, "shapes").triples().len(), 5);
    assert_eq!(graph(&dataset, "pending").triples().len(), 0);
    assert!(dataset.graph(&review("unknown").into()).is_none());
    let g = dataset.default_graph();
    assert_eq!(g.triples().len(), 22);
    let bo = review("bo");
    for class in ["Researcher", "Reviewer"] {
        assert!(g.contains(&Triple::new(bo.clone(), rdf::TYPE, review(class))));
    }
    let home = object(g, bo.clone(), review("home"));
    let TermRef::BlankNode(room) = home else {
        panic!()
    };
    assert_eq!(object(g, bo.clone(), review("office")), home);
    assert!(g.contains(&Triple::new(room, rdf::TYPE, review("Address"))));
    let TermRef::BlankNode(address) = object(g, bo.clone(), review("address")) else {
        panic!()
    };
    assert_ne!(address, room);
    assert_eq!(
        object(g, address, review("city")),
        Term::from(Literal::new_language_tagged_literal("თბილისი", "ka").unwrap()).as_ref()
    );
    assert_eq!(
        object(g, bo.clone(), review("num")),
        Term::from(Literal::new_typed_literal("01", xsd::INTEGER)).as_ref()
    );
    let route = list(g, object(g, bo.clone(), review("itinerary")));
    assert_eq!(
        route,
        [
            Term::from(review("lab")).as_ref(),
            Term::from(review("west")).as_ref(),
            Term::from(review("lab")).as_ref()
        ]
    );
    let asserted = Triple::new(bo, review("employer"), review("lab"));
    assert!(g.contains(&asserted));
    assert_eq!(
        object(g, review("claim"), rdf::REIFIES),
        Term::from(asserted).as_ref()
    );
}

#[test]
fn rdf_membership_is_a_set_but_origins_and_list_positions_survive() {
    let dataset = Dataset::parse(IDENTITY).unwrap();
    let g = dataset.default_graph();
    let bo = review("bo");
    assert_eq!(dataset.triple_count(), 25);
    let topic = Triple::new(bo.clone(), review("topic"), review("logic"));
    let origins = g.origins(&topic);
    assert_eq!(origins.len(), 2);
    assert_ne!(origins[0], origins[1]);
    for range in origins {
        assert_eq!(
            &IDENTITY[usize::from(range.start())..usize::from(range.end())],
            "logic"
        );
    }
    for lexical in ["01", "1"] {
        assert!(g.contains(&Triple::new(
            bo.clone(),
            review("badge"),
            Literal::new_typed_literal(lexical, xsd::INTEGER)
        )));
    }
    let arabic =
        Literal::new_directional_language_tagged_literal("بو", "ar", BaseDirection::Rtl).unwrap();
    assert!(g.contains(&Triple::new(bo.clone(), review("label"), arabic)));
    assert_eq!(
        object(g, bo.clone(), review("office")),
        object(g, bo.clone(), review("meetingPlace"))
    );
    let rooms = ["office", "priorOffice", "backupOffice"].map(|p| object(g, bo.clone(), review(p)));
    assert_eq!(
        rooms
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    assert!(list(g, object(g, bo.clone(), review("emptyRoute"))).is_empty());
    let route = list(g, object(g, bo, review("route")));
    assert_eq!(route.len(), 3);
    assert_eq!(route[0], route[2]);
    assert_ne!(route[0], route[1]);
}

#[test]
fn one_label_scope_across_graphs_but_fresh_between_loads() {
    let first = Dataset::parse(SOURCES).unwrap();
    let second = Dataset::parse(SOURCES).unwrap();
    assert_eq!(first.blank_count(), 1);
    assert_eq!(first.triple_count(), 12);
    assert_eq!(first.named_graphs().len(), 3);
    assert_eq!(graph(&first, "corrections").triples().len(), 0);
    let office = |g: &Graph| object(g, review("bo"), review("office")).into_owned();
    let room = office(graph(&first, "directory"));
    assert_eq!(room, office(graph(&first, "survey")));
    assert_eq!(room, office(graph(&first.clone(), "directory")));
    assert_ne!(room, office(graph(&second, "directory")));
    let g = first.default_graph();
    let west = Triple::new(review("bo"), review("employer"), review("west"));
    let east = Triple::new(review("bo"), review("employer"), review("east"));
    assert_eq!(
        object(g, review("c1"), rdf::REIFIES),
        Term::from(west.clone()).as_ref()
    );
    assert_eq!(
        object(g, review("c2"), rdf::REIFIES),
        Term::from(west.clone()).as_ref()
    );
    assert_eq!(
        object(g, review("c3"), rdf::REIFIES),
        Term::from(east.clone()).as_ref()
    );
    let nested = Triple::new(review("c3"), rdf::REIFIES, east.clone());
    assert_eq!(
        object(g, review("c4"), rdf::REIFIES),
        Term::from(nested).as_ref()
    );
    assert!(!g.contains(&west));
    assert!(first.graphs().all(|(_, graph)| !graph.contains(&east)));
}

#[test]
fn itinerary_expands_nested_lists_and_preserves_dates() {
    let dataset = Dataset::parse(ITINERARY).unwrap();
    let travel = |name| NamedNode::new(format!("https://example.org/travel/{name}")).unwrap();
    assert_eq!(dataset.blank_count(), 9);
    assert_eq!(dataset.triple_count(), 32);
    let g = dataset.default_graph();
    let contacts = list(g, object(g, travel("journey"), travel("contacts")));
    assert_eq!(contacts.len(), 2);
    for (contact, n) in contacts.into_iter().zip([2, 0]) {
        let TermRef::BlankNode(person) = contact else {
            panic!()
        };
        assert_eq!(list(g, object(g, person, travel("speaks"))).len(), n);
    }
    let visits = list(g, object(g, travel("journey"), travel("visits")));
    let expected = ["outbound", "transfer", "returnLeg"].map(|s| Term::from(travel(s)));
    assert_eq!(
        visits,
        expected.iter().map(Term::as_ref).collect::<Vec<_>>()
    );
    let date = Literal::new_typed_literal("2026-12-20T07:30:00+04:00", xsd::DATE_TIME);
    assert!(g.contains(&Triple::new(travel("outbound"), travel("at"), date)));
}

#[test]
fn named_graph_blocks_union_without_crossing_graph_boundaries() {
    let d = Dataset::parse("graph _:x { _:x p _:x. }. graph _:x {}. graph _:x { _:x p _:x. _:x { p {} }. }. :: = <urn:x:>.").unwrap();
    assert_eq!(d.named_graphs().len(), 1);
    assert_eq!(d.default_graph().triples().len(), 0);
    let (GraphName::BlankNode(blank), g) = d.named_graphs().next().unwrap() else {
        panic!()
    };
    let t = Triple::new(
        blank.clone(),
        NamedNode::new("urn:x:p").unwrap(),
        blank.clone(),
    );
    assert_eq!(g.origins(&t).len(), 2);
    assert_eq!(g.triples().len(), 2);
    assert_eq!(d.blank_count(), 2);
}

#[test]
fn reject_programs_and_invalid_data_before_exposing_a_dataset() {
    for entry in [Entry::Program, Entry::Expression] {
        let src = if entry == Entry::Program {
            "a p b."
        } else {
            "a"
        };
        assert_eq!(
            Dataset::from_parse(&parse(src, entry)).unwrap_err().code,
            "D001"
        );
    }
    for (source, expected) in [
        ("x = import(\"./people.ebo\").", "S001"),
        ("a p missing::b.", "R002"),
        (":: = <urn:x:>. a missing::p b.", "R002"),
        (":: = <urn:x:>. a p missing::ns::b.", "R001"),
        (":: = <urn:x:>. a p <https://bad/%XX>.", "R002"),
        (":: = <urn:x:>. a p \"\\uD800\".", "D002"),
        (":: = <urn:x:>. a p \"ok\"@xx-123456789.", "D003"),
        (
            ":: = <urn:x:>. a p \"ok\"^^<http://www.w3.org/1999/02/22-rdf-syntax-ns#langString>.",
            "D003",
        ),
        (
            ":: = <urn:x:>. a p \"ok\"^^<http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString>.",
            "D003",
        ),
    ] {
        assert_eq!(
            Dataset::parse(source).unwrap_err().code,
            expected,
            "{source}"
        );
    }
}

#[test]
fn static_vocabularies_expand_without_fetching_or_guessing_separators() {
    let d = Dataset::parse(include_str!("../../../examples/names/defaults.ebo")).unwrap();
    let employer = Triple::new(
        review("bo"),
        review("employer"),
        NamedNode::new("https://example.org/org/lab").unwrap(),
    );
    assert_eq!(d.default_graph().origins(&employer).len(), 2);
    assert_eq!(
        object(d.default_graph(), review("bo"), review("seeAlso")),
        Term::from(NamedNode::new("https://example.org/rootleaf").unwrap()).as_ref()
    );
    let legacy = Dataset::parse(r#"namespace x "urn:x:". x::s x::p x::o."#).unwrap();
    let concrete = Dataset::parse("<urn:x:s> <urn:x:p> <urn:x:o>.").unwrap();
    assert!(legacy.is_isomorphic_to(&concrete));
    assert!(Dataset::parse("namespace x \"relative\". x::s x::p x::o.").is_err());
}

#[test]
fn logical_source_uses_one_fragment() {
    let p = ebo_syntax::parse("bo: Researcher.", ebo_syntax::Entry::Dataset);
    let d = ebo_data::Dataset::from_parse_at(&p, "https://example.org/a?x=1#old").unwrap();
    assert!(d.to_ebo().contains("<https://example.org/a?x=1#bo>"));
}

#[test]
fn edits_keep_the_numbers_of_the_triples_that_stay() {
    let fact = |i: usize| Triple::new(review(&format!("s{i}")), review("p"), review("o"));
    let name = GraphName::DefaultGraph;
    let (all, places) = Dataset::placed((0..3000).chain([7, 2999]).map(fact));
    assert_eq!(places.len(), 3002);
    assert_eq!(places[3000..], [7, 2999]);
    let gone = Dataset::from_triples((10..2990).map(fact));
    let mut left = all.difference_at(&name, &gone).unwrap();
    let row = all.default_graph().row(&fact(2995)).unwrap();
    assert_eq!(left.default_graph().row(&fact(2995)), Some(row));
    assert_eq!(left.default_graph().position(row), Some(15));
    assert_eq!(left.default_graph().row(&fact(10)), None);
    // A graph that lost most of its triples can drop their names.
    assert!(left.default_graph().is_sparse() && !all.default_graph().is_sparse());
    let before: Vec<_> = left.to_ebo().lines().map(String::from).collect();
    left.compact(&name);
    assert_eq!(left.default_graph().name_count(), 22);
    assert!(left.to_ebo().lines().eq(before));
    assert_eq!(all.triple_count(), 3000);
}
