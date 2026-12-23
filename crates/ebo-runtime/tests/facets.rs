use ebo_data::Dataset;
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};
use std::cell::Cell;

const MIXED: &str = r#":: = <https://example.org/>.
bo: Researcher { office _:a }.
ada: Reviewer.
graph campus { _:a { label "lab" }. }.
graph empty {}.
broken = 1 / 0.
unused = src::<https://unavailable.invalid/unused.ebo>.
privateHypothesis = graph { ada: Researcher. }.
pub hypothesis = graph { bo: Reviewer. }.
std::rdf::load("./forbidden.ttl").
"#;

#[test]
fn static_extraction_has_zero_dependency_requests_and_zero_host_reads() {
    let pure = Dataset::extract(MIXED).unwrap();
    assert!(Dataset::parse(MIXED).is_err());
    assert_eq!(pure.triple_count(), 4);
    assert_eq!(pure.blank_count(), 1);
    assert_eq!(pure.named_graphs().len(), 2);
    assert!(pure.is_isomorphic_to(&Dataset::parse(&pure.to_ebo()).unwrap()));
    for (expr, source) in [
        ("dataset(people)", "people = src::people."),
        ("dataset(...people, ...people)", "people = src::people."),
        ("dataset(src::people)", ""),
        ("read(src::people)", "read = dataset."),
        (
            "read(alias)",
            "source = src::people. alias = (source). read = dataset.",
        ),
        (
            "read(...alias)",
            "source = src::people. alias = source. { dataset } = std::rdf. read = dataset.",
        ),
        ("{ copy = dataset. copy(src::people) }", ""),
        (
            "inside(22)",
            "inside(read) = { read = std::rdf::dataset. read(src::people) }.",
        ),
        (
            "{ people = src::people. alias = people. dataset(alias) }",
            "other = { pub people = 3. }. get(people) = people::name.",
        ),
        (
            "{ source = src::people. { people = source. dataset(people) } }",
            "people = 42. pub { people }.",
        ),
        ("syntax(people)", "people = src::people."),
        ("snapshot(people)", "people = src::people."),
        (
            "selectGraph(people, <https://example.org/campus>)",
            "people = src::people.",
        ),
    ] {
        let deps = Cell::new(0);
        let effects = Cell::new(0);
        let entry = Source::new(
            "main",
            format!("...std::rdf::prelude. {source} result = {expr}."),
        );
        let program = Program::link(entry, |from, req| {
            if from == "main" && req == "src::people" {
                return Ok(Source::new("people", MIXED));
            }
            deps.set(deps.get() + 1);
            Err(format!("forbidden request for {req}"))
        })
        .unwrap_or_else(|e| panic!("{expr}: {e}"));
        assert!(program.module(1).facet_only);
        let mut deny = |_: &str, _: &str| {
            effects.set(effects.get() + 1);
            Err("unexpected effect".to_string())
        };
        let mut engine = Engine::new(&program, &mut deny);
        let mut report = engine
            .run_checked(Some("result"))
            .unwrap_or_else(|e| panic!("{expr}: {e}"));
        match report.values.pop().unwrap().1 {
            Value::Graph(g) if !expr.starts_with("selectGraph") => {
                assert!(g.dataset.is_isomorphic_to(&pure))
            }
            Value::Graph(g) => assert_eq!(g.dataset.triple_count(), 1),
            Value::ResourceSyntax(s) => {
                assert!(expr.starts_with("syntax"));
                assert_eq!(s.text(), MIXED);
                assert!(s.reflect().dataset.triple_count() > 20)
            }
            Value::Snapshot(s) => assert_eq!(s.facts().len(), 3),
            other => panic!("{}", other.kind()),
        }
        assert_eq!((deps.get(), effects.get()), (0, 0));
    }
    assert_eq!(
        Dataset::extract("a: Researcher.").unwrap().triple_count(),
        1
    );
    for bad in [
        ":: = <urn:x:>. x p missing::value.",
        ":: = <urn:x:>. x p $value.",
        ":: = <urn:x:>. x { p }.",
        ":: = <urn:x:>. graph g { ...computed. }.",
    ] {
        assert!(Dataset::extract(bad).is_err(), "silently accepted {bad}");
    }
}

#[test]
fn a_second_edge_can_upgrade_static_data_to_a_live_namespace() {
    let main = "...std::rdf::prelude. data = dataset(src::a). result = src::b::number.";
    let program = Program::link(Source::new("main", main), |_, req| match req {
        "src::a" => Ok(Source::new(
            "a",
            "pub number = src::c::k. :: = <urn:x:>. bo: Person.",
        )),
        "src::b" => Ok(Source::new("b", "pub { number } = src::a.")),
        "src::c" => Ok(Source::new("c", "pub k = 13.")),
        _ => Err("unexpected request".into()),
    })
    .unwrap();
    assert_eq!(program.modules().len(), 4);
    assert!(!program.module(1).facet_only);
    let mut deny = |_: &str, _: &str| Err("unexpected effect".to_string());
    let mut engine = Engine::new(&program, &mut deny);
    let report = engine.run_checked(Some("result")).unwrap();
    assert!(matches!(report.values[0].1, Value::Integer(13)));
}
#[test]
fn static_demand_follows_prelude_aliases_without_guessing_by_spelling() {
    let main = r#"...project::prelude. d = src::people.
        result = readData(d). keys = subjects(d, [<https://example.org/bo>])."#;
    let mut seen = vec![];
    let program = Program::link(Source::new("main", main), |_, req| {
        seen.push(req.to_owned());
        Ok(match req {
            "project::prelude" => Source::new(
                "prelude",
                "pub readData = std::rdf::dataset. pub { subjects } = std::relations.",
            ),
            "src::people" => Source::new("people", MIXED),
            _ => panic!("unwanted dependency {req}"),
        })
    })
    .unwrap();
    assert_eq!(seen, ["project::prelude", "src::people"]);
    assert!(
        program
            .modules()
            .iter()
            .any(|m| m.source.location == "people" && m.facet_only)
    );
    let mut deny = |_: &str, _: &str| -> Result<Source, String> { panic!("unexpected effect") };
    let mut engine = Engine::new(&program, &mut deny);
    assert!(matches!(
        engine.run_checked(Some("result")).unwrap().values[0].1,
        Value::Graph(_)
    ));

    // A user declaration called dataset can inspect public members. It
    // needs their dependencies and a single read of each declared source.
    let entry = "dataset(r) = r::n. result = dataset(src::people).";
    let mut seen = vec![];
    let program = Program::link(Source::new("main", entry), |_, req| {
        seen.push(req.to_owned());
        Ok(match req {
            "src::people" => Source::new("people", "pub n = src::inner::value."),
            "src::inner" => Source::new("inner", "pub value = 13."),
            _ => panic!("unexpected {req}"),
        })
    })
    .unwrap();
    assert_eq!(seen, ["src::people", "src::inner"]);
    let mut engine = Engine::new(&program, &mut deny);
    assert!(matches!(
        engine.run_checked(Some("result")).unwrap().values[0].1,
        Value::Integer(13)
    ));
}
