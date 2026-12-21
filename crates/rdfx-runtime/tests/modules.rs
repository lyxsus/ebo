use rdfx_modules::{Program, Result, Source};
use rdfx_runtime::{
    algebra::{Reason, Rows, Step},
    program::{Engine, Report, Value},
};
use std::{path::Path, rc::Rc};

fn read(from: &str, path: &str) -> std::result::Result<Source, String> {
    let source = Path::new(from)
        .parent()
        .unwrap()
        .join(path)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(&source).map_err(|e| e.to_string())?;
    Ok(Source::new(source.to_str().unwrap(), text))
}
fn example(path: &str) -> Source {
    read(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/index"),
        path,
    )
    .unwrap()
}
fn run(source: Source) -> Result<Report> {
    let program = Program::link(source, read)?;
    Engine::new(&program, &mut read).run(None)
}
fn value<'a>(report: &'a Report, name: &str) -> &'a Value {
    &report.values.iter().find(|(n, _)| n == name).unwrap().1
}
fn rows<'a>(report: &'a Report, name: &str) -> &'a Rows {
    let Value::Rows(rows) = value(report, name) else {
        panic!("missing result {name}")
    };
    rows
}
fn names(rows: &Rows) -> Vec<&str> {
    rows.keys
        .keys()
        .map(|key| {
            key[0]
                .text()
                .strip_prefix("https://example.org/review/")
                .unwrap()
        })
        .collect()
}

#[test]
fn a_shared_paper_is_stricter_than_two_independent_papers() {
    let original = example("queries/witnesses.rdfx");
    for import in [
        r#"lib = import("./library.rdfx")."#,
        r#"import "./library.rdfx" as lib."#,
        r#"import {pool} from "./library.rdfx"."#,
    ] {
        let mut source = original.clone();
        source.text = source
            .text
            .replace(r#"lib = import("./library.rdfx")."#, import);
        if import.contains("{pool}") {
            source.text = source.text.replace("lib::pool", "pool");
        }
        let report = run(source).unwrap();
        assert_eq!(names(rows(&report, "same")), ["bo", "cy"]);
        assert_eq!(names(rows(&report, "separate")), ["bo", "cy", "di", "eli"]);
        assert_eq!(rows(&report, "same").witness_count(), 2);
        assert_eq!(rows(&report, "separate").witness_count(), 5);
    }
}

#[test]
fn shortlist_counts_distinct_works_and_explains_exclusions() {
    let report = run(example("queries/shortlist.rdfx")).unwrap();
    let result = rows(&report, "rows");
    assert_eq!(names(result), ["bo", "eli"]);
    assert_eq!(report.observations.len(), 3);
    let [
        Value::Explanation {
            negative: false,
            key: bo,
            ..
        },
        Value::Explanation {
            negative: true,
            key: cy,
            ..
        },
        Value::Explanation {
            negative: true,
            key: di,
            ..
        },
    ] = report.observations.as_slice()
    else {
        panic!()
    };
    assert!(result.reason(bo).is_none());
    assert_eq!(
        result.keys[bo][0]
            .iter()
            .filter(|step| matches!(step.as_ref(), Step::Absent { .. }))
            .count(),
        2
    );
    let Some(Reason::Count {
        column,
        required: 2,
        groups,
    }) = result.reason(cy)
    else {
        panic!()
    };
    assert_eq!(column, "?w");
    assert_eq!(groups.len(), 1);
    let (paper, proofs) = groups.first_key_value().unwrap();
    assert!(paper.text().ends_with("/c1"));
    assert_eq!(proofs.len(), 2);
    let Some(Reason::Excluded { pattern, witnesses }) = result.reason(di) else {
        panic!()
    };
    assert_eq!(pattern, "colleague");
    let Step::Body { terms, .. } = witnesses[0][0].as_ref() else {
        panic!()
    };
    assert!(terms["?org"].text().ends_with("/lab"));
    assert!(terms["?a"].text().ends_with("/ada"));
}

#[test]
fn absent_exclusions_require_a_complete_view() {
    let mut source = example("queries/shortlist.rdfx");
    source.text = source.text.replace(", complete: [author, employer]", "");
    let report = run(source).unwrap();
    let result = rows(&report, "rows");
    assert!(result.keys.is_empty());
    assert_eq!(
        result.rejected.values().filter(|r| r.incomplete()).count(),
        2
    );
    assert!(
        result
            .rejected
            .values()
            .any(|r| matches!(r, Reason::Excluded { .. }))
    );
    assert!(
        result
            .rejected
            .values()
            .any(|r| matches!(r, Reason::Count { .. }))
    );
}

#[test]
fn private_witnesses_are_fresh_even_when_the_plan_is_reused() {
    let report = run(example("compiler/reuse.rdfx")).unwrap();
    let (a, b) = (rows(&report, "once"), rows(&report, "twice"));
    assert_eq!(a.keys.len(), 7);
    assert!(a.keys.keys().eq(b.keys.keys()));
    assert_eq!((a.witness_count(), b.witness_count()), (9, 13));
    let Value::Explanation { key, .. } = &report.observations[1] else {
        panic!()
    };
    let pairs: std::collections::BTreeSet<Vec<_>> = b.keys[key]
        .iter()
        .map(|proof| {
            proof
                .iter()
                .map(|step| {
                    let Step::Body { terms, .. } = step.as_ref() else {
                        panic!()
                    };
                    terms["?t"].text()
                })
                .collect()
        })
        .collect();
    assert_eq!(pairs.len(), 4);
}

#[test]
fn a_retraction_can_change_evidence_alone() {
    let report = run(example("queries/what-if.rdfx")).unwrap();
    for (name, keys, witnesses) in [
        ("before", 7, 9),
        ("middle", 7, 8),
        ("after", 6, 7),
        ("changed", 1, 2),
    ] {
        let r = rows(&report, name);
        assert_eq!((r.keys.len(), r.witness_count()), (keys, witnesses));
    }
    let report = run(example("queries/certain.rdfx")).unwrap();
    assert_eq!(rows(&report, "answers").keys.len(), 7);
    let topics = rows(&report, "reasons");
    assert_eq!(topics.keys.len(), 7);
    assert_eq!(
        topics
            .project(&["?r".into(), "?w".into()])
            .unwrap()
            .keys
            .len(),
        6
    );
}

#[test]
fn alias_loops_and_strict_cycles_are_independently_reported() {
    let program = Program::link(example("names/cycle-a.rdfx"), read).unwrap();
    let mut reader = read;
    let mut engine = Engine::new(&program, &mut reader);
    for (key, code) in [("openAlias", "M005"), ("strict", "M006")] {
        let e = engine.select(key).err().unwrap();
        assert_eq!(e.code, code);
        assert!(e.notes.iter().any(|n| n.contains("cycle-a.rdfx:")));
        assert!(e.notes.iter().any(|n| n.contains("cycle-b.rdfx:")));
    }
    let Value::Iri(fellow) = engine.select("Fellow").unwrap() else {
        panic!()
    };
    assert_eq!(fellow.as_str(), "https://example.org/people/Fellow");
    let Value::Iri(i) = engine.select("Researcher").unwrap() else {
        panic!()
    };
    assert_eq!(i.as_str(), "https://example.org/people/Researcher");
}
#[test]
fn shared_imports_keep_identity_and_instantiation_allocates_fresh_blanks() {
    let program = Program::link(example("names/instances.rdfx"), read).unwrap();
    let mut reader = read;
    let mut engine = Engine::new(&program, &mut reader);
    let report = engine.run(None).unwrap();
    assert!(matches!(value(&report, "same"), Value::Bool(true)));
    assert!(matches!(value(&report, "shape"), Value::Bool(true)));
    assert_eq!(rows(&report, "shared").keys.len(), 1);
    assert!(rows(&report, "independent").keys.is_empty());
    let [a, b, fresh] = ["a::directory", "b::directory", "fresh::directory"].map(|path| {
        let Value::Graph(g) = engine.select(path).unwrap() else {
            panic!()
        };
        g
    });
    assert!(Rc::ptr_eq(&a, &b));
    let blank = |g: &rdfx_runtime::view::Data| {
        g.dataset
            .default_graph()
            .triples()
            .next()
            .unwrap()
            .object
            .clone()
    };
    assert_ne!(blank(&a), blank(&fresh));
}
#[test]
fn namespace_origins_closed_selection_and_lexical_capture() {
    let program = Program::link(example("names/collisions.rdfx"), read).unwrap();
    let mut reader = read;
    let mut engine = Engine::new(&program, &mut reader);
    let Value::Candidates(origins) = engine.select("origins").unwrap() else {
        panic!()
    };
    assert_eq!(origins.len(), 1);
    assert_eq!(origins[0].origins.len(), 2);
    let Value::Candidates(conflict) = engine.select("conflict").unwrap() else {
        panic!()
    };
    assert_eq!(conflict.len(), 2);
    let e = engine.select("ambiguous::Researcher").err().unwrap();
    assert_eq!(e.code, "M004");
    assert_eq!(e.notes.len(), 2);
    assert_eq!(engine.select("a::Missing").err().unwrap().code, "M003");
    let report = run(example("names/shadow.rdfx")).unwrap();
    let Value::List(values) = value(&report, "triple") else {
        panic!()
    };
    let [Value::String(s), Value::Iri(x), Value::Iri(y)] = values.as_slice() else {
        panic!()
    };
    assert_eq!(s, "temporary");
    assert_eq!(x.as_str(), "https://example.org/review/Researcher");
    assert_eq!(y.as_str(), "https://example.org/people/Researcher");
    let report = run(example("names/templates.rdfx")).unwrap();
    for name in ["fixed", "dynamic"] {
        let Value::Iri(i) = value(&report, name) else {
            panic!()
        };
        assert_eq!(i.as_str(), "https://example.org/org/lab");
    }
    let report = run(example("names/traversal.rdfx")).unwrap();
    let Value::Rows(r) = &report.observations[0] else {
        panic!()
    };
    assert_eq!(names(r), ["batumi", "tbilisi"]);
}

fn inline(code: &str) -> Result<Report> {
    run(Source::new("main.rdfx", format!(":: = <urn:t:>. {code}")))
}

#[test]
fn unresolved_candidates_survive_joins_in_both_orders_until_decided() {
    let result = inline(
        r#"
        ctx = snapshot(graph { bo inPool yes. bo authored b1. bo banned yes. }).
        pool = pattern(?r) { ?r inPool yes. }.
        authoredBy = pattern(?w,?r) { ?r authored ?w. }.
        refused = pattern(?r) { ?r refusedBy board. }.
        bannedBy = pattern(?r) { ?r banned yes. }.
        unverified = pool - refused.
        left = match(ctx, unverified & authoredBy).
        right = match(ctx, authoredBy & unverified).
        hidden = match(ctx, project(unverified & authoredBy,?r)).
        decided = match(ctx, unverified - bannedBy).
        known = match(ctx, unverified | pool).
        materialized = match(ctx,pool) - project(left,?r).
        countLeft = match(ctx, atLeast(authoredBy,2,by:?r,distinct:?w) & pool).
    "#,
    )
    .unwrap();
    for name in ["left", "right", "hidden", "materialized"] {
        let r = rows(&result, name);
        assert!(r.keys.is_empty());
        assert_eq!(r.rejected.len(), 1);
        assert!(r.rejected.values().all(Reason::incomplete));
    }
    assert!(
        matches!(rows(&result,"decided").rejected.values().next(),Some(Reason::Excluded{pattern,..}) if pattern=="bannedBy")
    );
    assert_eq!(rows(&result, "known").keys.len(), 1);
    assert!(rows(&result, "known").rejected.is_empty());
    assert!(matches!(
        rows(&result, "countLeft").rejected.values().next(),
        Some(Reason::Count { required: 2, .. })
    ));
}

#[test]
fn schema_alignment_projection_and_private_slots() {
    let report = inline(
        r#"
        ctx = snapshot(graph { a { p b,c; q d }. d r e. }).
        ab = pattern(?x,?y) { ?x p ?y. }.
        ba = project(ab,?y,?x).
        hidden = pattern(?x) { ?x p ?y. }.
        expose = pattern(?y) { ?y r ?t. }.
        either = match(ctx,ab | ba).
        reversed = match(ctx,ba & ab).
        private = match(ctx,hidden & expose).
        emptyKey = match(ctx,project(ab)).
        identity = match(ctx, pattern() {} & ab).
    "#,
    )
    .unwrap();
    let either = rows(&report, "either");
    assert_eq!(either.columns, ["?x", "?y"]);
    assert_eq!(either.keys.len(), 2);
    assert_eq!(either.witness_count(), 4);
    assert_eq!(rows(&report, "reversed").columns, ["?y", "?x"]);
    assert_eq!(rows(&report, "reversed").keys.len(), 2);
    assert_eq!(rows(&report, "private").witness_count(), 2);
    assert_eq!(rows(&report, "private").keys.len(), 1);
    assert_eq!(rows(&report, "emptyKey").keys.len(), 1);
    assert_eq!(rows(&report, "emptyKey").witness_count(), 2);
    assert_eq!(rows(&report, "identity").keys.len(), 2);
}

#[test]
fn schema_and_capture_errors_have_locations_and_do_not_return_empty_success() {
    for (code, expected) in [
        (
            "p = pattern(?x) { ?x prop ?hidden. }. bad = project(p,?hidden).",
            "P001",
        ),
        (
            "p = pattern(?x) { ?x prop ?hidden. }. bad = project(p,?x,?x).",
            "P001",
        ),
        (
            "p = pattern(?x) { ?x prop ?hidden. }. bad = p | project(p).",
            "P001",
        ),
        (
            "p = pattern(?x) { ?x prop ?hidden. }. bad = atLeast(p,1,by:?x,distinct:?hidden).",
            "P001",
        ),
        ("p = pattern(?x) { ?x prop $missing. }.", "R002"),
        (
            "p = pattern(?x) { ?x prop y. }. bad = match(snapshot(graph {}),p). why(bad, y:a).",
            "P001",
        ),
        ("v(x) = 1. bad = v().", "P001"),
        ("v = vocabulary(<urn:test:>). bad = v::(3).", "M007"),
    ] {
        let e = inline(code).err().unwrap();
        assert_eq!(e.code, expected, "{code} => {e}");
        assert!(e.site.contains("main.rdfx:1:"));
    }
}

#[test]
fn dataset_constants_named_views_and_graph_scoped_blank_nodes() {
    let report = run(example("queries/dataset.rdfx")).unwrap();
    for (name, expected) in [
        ("shared", "bo"),
        ("tagged", "bo"),
        ("exact", "bo"),
        ("quoted", "claim"),
        ("places", "lab"),
        ("checks", "check"),
    ] {
        assert_eq!(names(rows(&report, name)), [expected]);
    }
    for name in ["different", "absent"] {
        assert!(rows(&report, name).keys.is_empty());
    }
    let err = inline("x = snapshot(graph {}, named: missing).")
        .err()
        .unwrap();
    assert!(err.message.contains("missing graph"));
    let report = inline(
        r#"
        ctx = snapshot(graph { a { p "v"@en, "v", "v"@fr, true }. }).
        r = match(ctx,pattern(?x) { a p ?x. }).
        why(r,x:"v"@en).
        why(r,x:"v").
        why(r,x:true).
    "#,
    )
    .unwrap();
    assert_eq!(rows(&report, "r").keys.len(), 4);
    for v in &report.observations {
        let Value::Explanation { rows, key, .. } = v else {
            panic!()
        };
        assert_eq!(rows.keys[key].len(), 1);
    }
}
#[test]
fn a_signature_promise_is_distinct_from_a_membership_filter() {
    let report = run(example("queries/hints.rdfx")).unwrap();
    let [Value::Rows(promised), Value::Rows(selected)] = report.observations.as_slice() else {
        panic!()
    };
    assert_eq!(names(promised), ["bo", "cy", "di", "eli"]);
    assert_eq!(names(selected), ["bo", "di", "eli"]);
    let obligations = promised.unproven();
    assert_eq!(obligations.len(), 1);
    let issue = obligations.first().unwrap();
    assert!(issue.value.text().ends_with("/cy"));
    assert!(issue.class.as_str().ends_with("/Researcher"));
}

#[test]
fn equal_content_does_not_collapse_modules_or_fresh_graph_identities() {
    let p = Program::link(
        Source::new(
            "entry",
            r#"a = import("left"). b = import("right").
        same = sameInstance(a,b). term = a::Entity == b::Entity.
        d = a::data == b::data. shape = isomorphic(a::data,b::data)."#,
        ),
        |_, path| {
            Ok(Source::new(
                path,
                "Entity = <urn:E>. data = graph { _:room <urn:p> <urn:o>. }.",
            ))
        },
    )
    .unwrap();
    assert_eq!(p.modules().len(), 3);
    assert_eq!(p.module(1).digest, p.module(2).digest);
    let report = Engine::new(&p, &mut read).run(None).unwrap();
    for (name, expected) in [
        ("same", false),
        ("term", true),
        ("d", false),
        ("shape", true),
    ] {
        assert!(
            matches!(value(&report,name),Value::Bool(b) if *b==expected),
            "{name}"
        );
    }
}

#[test]
fn grounded_reexports_do_not_lose_alternatives_through_aliases() {
    let sources = [
        r#"a = import("1"). all = candidates(a,"Item")."#,
        r#"b = import("2"). m = b. Item = m::Item."#,
        r#"a = import("1"). c = import("3"). reexport(a,"Item"). reexport(c,"Item"). Item = <urn:x>."#,
        r#"Item = <urn:y>."#,
    ];
    let p = Program::link(Source::new("0", sources[0]), |_, path| {
        Ok(Source::new(path, sources[path.parse::<usize>().unwrap()]))
    })
    .unwrap();
    let mut reader = read;
    let mut engine = Engine::new(&p, &mut reader);
    let Value::Candidates(all) = engine.select("all").unwrap() else {
        panic!()
    };
    assert_eq!(all.len(), 2);
    assert_eq!(engine.select("a::Item").err().unwrap().code, "M004");
}

#[test]
fn a_module_alias_loop_stays_ungrounded_without_an_initial_value() {
    let p = Program::link(
        Source::new("0", r#"m = a. a = import("1"). X = (m::X)."#),
        |_, path| {
            Ok(Source::new(
                path,
                if path == "1" {
                    r#"b = import("0"). X = b::X."#
                } else {
                    r#"m = a. a = import("1"). X = (m::X)."#
                },
            ))
        },
    )
    .unwrap();
    assert!(p.candidates(0, "X").is_empty());
    assert_eq!(
        Engine::new(&p, &mut read).select("X").err().unwrap().code,
        "M005"
    );
}

#[test]
fn repeat_loads_keep_one_source_revision_but_have_disjoint_blank_scopes() {
    let program = Program::link(
        Source::new(
            "main",
            r#"
        a = load("facts.ttl"). alias = a. b = load("facts.ttl").
        p = pattern(?room) { <urn:x> <urn:p> ?room. }.
        left = match(snapshot(a),p).
        shared = left & match(snapshot(alias),p).
        fresh = left & match(snapshot(b),p).
    "#,
        ),
        read,
    )
    .unwrap();
    let mut count = 0;
    let mut read = |_: &str, path: &str| {
        count += 1;
        Ok(Source::new(path, "<urn:x> <urn:p> _:room ."))
    };
    let report = Engine::new(&program, &mut read).run(None).unwrap();
    assert_eq!(count, 2);
    assert_eq!(rows(&report, "shared").keys.len(), 1);
    assert!(rows(&report, "fresh").keys.is_empty());
    let mut revision = 0;
    let mut drifting = |_: &str, path: &str| {
        revision += 1;
        Ok(Source::new(
            path,
            format!("<urn:x> <urn:p> _:room{revision} ."),
        ))
    };
    let err = Engine::new(&program, &mut drifting)
        .run(None)
        .err()
        .unwrap();
    assert!(err.message.contains("changed during evaluation"));
}

#[test]
fn repeated_subplans_do_not_unroll_an_exponential_empty_search_or_publish_partial_results() {
    let mut src =
        String::from("ctx = snapshot(graph { a p b. a p c. }). a0 = pattern(?r) { ?r p ?x. }. ");
    for i in 0..32 {
        src.push_str(&format!("a{} = a{i} & a{i}. ", i + 1));
    }
    src.push_str("rows = match(ctx,a32).");
    let empty = inline(&src.replace("?r p ?x", "?r missing ?x")).unwrap();
    assert!(rows(&empty, "rows").keys.is_empty());
    let err = inline(&src).err().unwrap();
    assert!(err.message.contains("materialized evidence"));
}

#[test]
fn unsupported_value_annotations_cannot_disappear_through_forwarding() {
    for source in [
        "age: Person = 17.",
        "other = 17. age: Person = other. copied = age.",
        "read(n: Person) = n. age = read(17).",
    ] {
        assert_eq!(inline(source).err().unwrap().code, "R001");
    }
    let p = Program::link(Source::new("root", r#"x = import("typed")."#), |_, path| {
        Ok(Source::new(
            path,
            "other = <urn:item>. X: <urn:Person> = other.",
        ))
    })
    .unwrap();
    let mut reader = read;
    let mut engine = Engine::new(&p, &mut reader);
    assert!(matches!(engine.select("x::other").unwrap(), Value::Iri(_)));
    assert_eq!(engine.select("x::X").err().unwrap().code, "R001");
}
