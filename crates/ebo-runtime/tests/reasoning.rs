use ebo_modules::{Problem, Program, Source};
use ebo_runtime::{
    algebra::{Rows, Step},
    program::{Engine, Report, Value},
    reason::{Basis, Trace},
    types::Status,
    validation,
};
use std::collections::{BTreeSet, HashSet};

const HEADER: &str = r#"
:: = <urn:test:>.
sh:: = <http://www.w3.org/ns/shacl#>.
rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
owl:: = <http://www.w3.org/2002/07/owl#>.
xsd:: = <http://www.w3.org/2001/XMLSchema#>.
"#;
fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected read {path}")
}
fn entry(src: &str) -> Program {
    Program::link(Source::new("reason.ebo", format!("{HEADER}{src}")), deny).unwrap()
}
fn run(src: &str) -> Report {
    Engine::new(&entry(src), &mut deny).run(None).unwrap()
}
fn failure(src: &str) -> Problem {
    Engine::new(&entry(src), &mut deny)
        .run(None)
        .err()
        .expect("expected diagnostic")
}
fn rows(v: &Value) -> &Rows {
    let Value::Rows(r) = v else {
        panic!("expected rows")
    };
    r
}
fn report(v: &Value) -> &validation::Report {
    let Value::Validation(r) = v else {
        panic!("expected validation")
    };
    r
}
fn column(v: &Value) -> Vec<&str> {
    rows(v)
        .keys
        .keys()
        .map(|k| k[0].text().strip_prefix("urn:test:").unwrap())
        .collect()
}

fn rules(proof: &Trace) -> BTreeSet<&'static str> {
    let mut seen = HashSet::new();
    let mut names = BTreeSet::new();
    for (id, f) in proof.steps() {
        match &f.basis {
            Basis::Asserted(a) => {
                assert_eq!(a.triple, f.triple);
                assert!(!a.origins.is_empty());
                assert!(!a.ranges.is_empty() || !a.events.is_empty());
            }
            Basis::Derived { rule, premises } => {
                assert!(!premises.is_empty());
                assert!(premises.iter().all(|p| *p < id && seen.contains(p)));
                names.insert(*rule);
            }
        }
        assert!(seen.insert(id));
    }
    assert!(proof.roots().iter().all(|id| seen.contains(id)));
    names
}

#[test]
fn rdfs_saturates_regardless_of_order_and_rebuilds_from_assertions() {
    let facts = [
        "uses rdfs::subPropertyOf job.",
        "job rdfs::subPropertyOf employedBy.",
        "employedBy rdfs::domain Staff.",
        "employedBy rdfs::range Company.",
        "Staff rdfs::subClassOf Person.",
        "Person rdfs::subClassOf Human.",
        "Human rdfs::subClassOf Person.",
        "bo uses lab.",
    ];
    for offset in 0..facts.len() {
        let mut rotated = facts;
        rotated.rotate_left(offset);
        let r = run(&format!(
            r#"
          source = graph {{ {} }}.
          p = pattern(?x: Human) {{ ?x employedBy lab. ?x: Person. lab: Company. }}.
          ctx = materialize(source,rdfsClosure).
          match(snapshot(source),p).
          match(snapshot(source,infer:subclass),p).
          match(ctx,p).
          match(remove(ctx,graph {{job rdfs::subPropertyOf employedBy.}}),p).
          match(ctx,pattern(?c){{Staff rdfs::subClassOf ?c.}}).
          match(ctx,pattern(?p){{uses rdfs::subPropertyOf ?p.}}).
        "#,
            rotated.join(" ")
        ));
        let v = &r.observations;
        assert!(column(&v[0]).is_empty() && column(&v[1]).is_empty());
        assert_eq!(column(&v[2]), ["bo"]);
        assert!(column(&v[3]).is_empty());
        assert_eq!(column(&v[4]), ["Human", "Person"]);
        assert_eq!(column(&v[5]), ["employedBy", "job"]);
        let Step::Body {
            derivations,
            checks,
            unproven,
            ..
        } = rows(&v[2]).keys.values().next().unwrap()[0][0].as_ref()
        else {
            panic!()
        };
        assert!(unproven.is_empty());
        assert_eq!(checks[0].status, Status::Established);
        let support: BTreeSet<_> = derivations
            .iter()
            .chain(checks[0].evidence.iter())
            .flat_map(rules)
            .collect();
        for rule in ["rdfs2", "rdfs3", "rdfs7", "rdfs9"] {
            assert!(support.contains(rule))
        }
    }
}

#[test]
fn some_values_from_never_generates_a_named_or_anonymous_endpoint() {
    let r = run(r#"
        schema = graph {
            Employee rdfs::subClassOf _:r.
            _:r { owl::onProperty employer; owl::someValuesFrom Company }.
            bo: Employee. lab: Company. west: Company.
        }.
        ctx = materialize(schema,owlRL).
        match(ctx,pattern(?x){bo employer ?x.}).
        match(ctx,pattern(?c){ bo: ?c. ?c owl::someValuesFrom Company. }).
        validate(ctx,graph {s {sh::targetNode bo; sh::property {sh::path employer;sh::minCount 1}}.}).
        augmented = schema | graph {cy employer lab.}.
        match(materialize(augmented,owlRL),pattern(?c){cy: ?c. ?c owl::someValuesFrom Company.}).
    "#);
    assert!(rows(&r.observations[0]).keys.is_empty());
    let c = rows(&r.observations[1]).keys.keys().next().unwrap();
    assert!(c[0].text().starts_with("_:"));
    assert_eq!(report(&r.observations[2]).results[0].count, Some(0));
    assert!(rows(&r.observations[3]).keys.contains_key(c));
}

#[test]
fn owl_rules_cover_resource_equality_property_joins_and_restrictions() {
    let r = run(r#"
        ctx = materialize(graph {
            bo worksFor lab.
            worksFor owl::inverseOf employs.
            employs owl::equivalentProperty hires.
            worksFor owl::sameAs job.
            bo owl::sameAs bob.
            west owl::sameAs lab.
            lab: Lab.
            Lab owl::equivalentClass Company.
            friend: owl::SymmetricProperty. bo friend cy.
            ancestor: owl::TransitiveProperty. a ancestor b. b ancestor c. c ancestor d.
            owner: owl::FunctionalProperty. task {owner a,b}.
            emailId: owl::InverseFunctionalProperty. cy emailId shared. di emailId shared.
            Ex {owl::onProperty worksFor;owl::someValuesFrom Company}.
            Any {owl::onProperty worksFor;owl::someValuesFrom owl::Thing}.
            Fixed {owl::onProperty worksFor;owl::hasValue lab}.
            All {owl::onProperty worksFor;owl::allValuesFrom Organization}.
            bo: All. eli: Fixed.
        },owlRL).
        match(ctx,pattern(?x){
            ?x job west. west hires ?x. ?x: Ex,Any,Fixed.
            lab: Organization. cy friend bo. a ancestor d. a owl::sameAs b.
            cy owl::sameAs di. eli worksFor lab.
        }).
        match(canonicalize(ctx),pattern(?x){ ?x job lab. }).
        match(ctx,pattern(?x){ ?x job lab. }).
    "#);
    assert_eq!(column(&r.observations[0]), ["bo", "bob", "eli"]);
    assert_eq!(column(&r.observations[1]), ["bo", "eli"]);
    assert_eq!(column(&r.observations[2]), ["bo", "bob", "eli"]);
    for proofs in rows(&r.observations[0]).keys.values() {
        let Step::Body { derivations, .. } = proofs[0][0].as_ref() else {
            panic!()
        };
        assert_eq!(derivations.len(), 11);
        for trace in derivations {
            rules(trace);
        }
    }
}

#[test]
fn contradiction_is_distinct_from_an_empty_relation() {
    for (facts, rule) in [
        ("a owl::sameAs b. b owl::differentFrom a.", "eq-diff1"),
        (
            "A owl::disjointWith B. x: A,C. C rdfs::subClassOf B.",
            "cax-dw",
        ),
        ("A owl::complementOf B. x: A,B.", "cls-com"),
        ("x: owl::Nothing.", "cls-nothing2"),
        ("p: owl::IrreflexiveProperty. x p x.", "prp-irp"),
        ("p: owl::AsymmetricProperty. x p y. y p x.", "prp-asyp"),
        ("p owl::propertyDisjointWith q. x p y. x q y.", "prp-pdw"),
        (
            "p: owl::FunctionalProperty. x {p y,z}. y owl::differentFrom z.",
            "eq-diff1",
        ),
    ] {
        let raw =
            format!("g = graph {{ {facts} }}. match(snapshot(g),pattern(?r){{?r absent x.}}).");
        assert!(rows(&run(&raw).observations[0]).keys.is_empty());
        let err = failure(&raw.replace("snapshot(g)", "materialize(g,owlRL)"));
        assert_eq!(err.code, "I001");
        assert!(err.message.contains(rule));
        assert!(
            err.notes
                .iter()
                .any(|s| s.contains("asserted at reason.ebo"))
        );
    }
}

#[test]
fn selected_targets_change_without_mutating_the_assertions() {
    let r = run(r#"
        source = graph { optedIn rdfs::range Student. Student rdfs::subClassOf Person. q optedIn bo. }.
        policy = graph { contact {sh::targetClass Person;sh::property {
           sh::path email; sh::minCount 1; sh::message "add a contact"; sh::severity sh::Warning
        }}. }.
        ctx = materialize(source,rdfsClosure).
        validate(source,policy).
        validate(ctx,policy).
        validate(asserted(ctx),policy).
        validate(remove(ctx,graph {q optedIn bo.}),policy).
    "#);
    for i in [0, 2, 3] {
        let data = report(&r.observations[i]);
        assert!(data.conforms() && data.targets.is_empty())
    }
    let data = report(&r.observations[1]);
    assert_eq!(data.targets.len(), 1);
    let v = &data.results[0];
    assert_eq!(v.focus.text(), "urn:test:bo");
    assert_eq!(v.path.as_ref().unwrap().text(), "urn:test:email");
    assert!(v.component.ends_with("#MinCountConstraintComponent"));
    assert!(v.message.contains("add a contact"));
    assert!(v.severity.text().ends_with("#Warning"));
    assert!(v.value.is_none() && v.values.is_empty());
    assert!(rules(&v.evidence).contains("rdfs3"));
    assert_eq!(v.source.assertions().len(), 4);
    assert_eq!(
        data.targets[0].selection.assertions()[0].triple[2].text(),
        "urn:test:Person"
    );
}

#[test]
fn qualified_counts_exclude_sibling_matches_only_when_requested() {
    let src = r#"
        data = graph { bo {job lab,west}. lab: Company,School. west: Company. }.
        policy = graph {
            root { sh::targetNode bo; sh::property first,second }.
            first { sh::path job; sh::qualifiedValueShape { sh::class Company };
                sh::qualifiedMinCount 2; sh::qualifiedValueShapesDisjoint true }.
            second { sh::path job; sh::qualifiedValueShape { sh::class School };
                sh::qualifiedMaxCount 1 }.
        }.
        validate(data,policy).
    "#;
    let r = run(src);
    let issues = &report(&r.observations[0]).results;
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].count, Some(1));
    assert_eq!(issues[0].branches.len(), 4);
    assert!(
        issues[0]
            .component
            .ends_with("#QualifiedMinCountConstraintComponent")
    );
    assert!(
        report(&run(&src.replace("Disjoint true", "Disjoint false")).observations[0]).conforms()
    );
}

#[test]
fn zero_targets_do_not_mask_an_unsupported_or_malformed_policy() {
    for (body, code) in [
        ("s sh::minCount 1.", "V001"),
        ("s {sh::property {sh::maxCount 0}}.", "V001"),
        ("s {sh::path p; sh::minCount -1}.", "V001"),
        ("s {sh::path p; sh::minCount 1,2}.", "V001"),
        ("s {sh::path p; sh::qualifiedMinCount 1}.", "V001"),
        ("s {sh::path p,q}.", "V001"),
        ("s {sh::path [p]}.", "V001"),
        ("s {sh::path {sh::alternativePath [p]}}.", "V001"),
        ("s sh::path _:bad. _:bad sh::inversePath _:bad.", "V001"),
        (
            "s sh::or _:loop. _:loop {rdf::first t; rdf::rest _:loop}.",
            "V001",
        ),
        ("s sh::node s.", "V002"),
        ("s sh::sparql _:constraint.", "V002"),
        ("s sh::datatype xsd::anyType.", "V002"),
        ("s: sh::NodeShape { sh::path p }.", "V001"),
        ("s: sh::PropertyShape.", "V001"),
        ("s sh::nodeKind sh::Other.", "V001"),
    ] {
        let err = failure(&format!(
            "validate(graph {{}},graph {{s sh::targetClass Nobody. {body}}})."
        ));
        assert_eq!(err.code, code, "{body}: {err}");
    }
}

#[test]
fn class_checks_follow_explicit_subclasses_even_without_global_materialization() {
    let r = run(r#"
        data = graph { bo: Fellow {employer lab}. Fellow rdfs::subClassOf Person.
            lab: Lab. Lab rdfs::subClassOf Company. Company rdfs::subClassOf Lab. }.
        policy = graph {
            Person: rdfs::Class, sh::NodeShape {
                sh::targetNode bo; sh::targetClass Fellow;
                sh::property { sh::path employer; sh::class Company }
            }.
            disabled { sh::deactivated true; sh::targetNode x; sh::class Company }.
        }.
        validate(data,policy).
        match(snapshot(data),pattern(?who){ ?who: Person. }).
    "#);
    let result = report(&r.observations[0]);
    assert!(result.conforms());
    assert_eq!(result.targets.len(), 1);
    assert!(rows(&r.observations[1]).keys.is_empty());
}

#[test]
fn datatype_tests_do_not_normalize_distinct_terms_or_accept_invalid_lexical_forms() {
    let r = run(r#"
        data = graph { bo {age "01"^^xsd::integer,1,"oops"^^xsd::integer;
            title "hello"@en; flag "yes"^^xsd::boolean; also "+21"^^xsd::int } . }.
        policy = graph {
            s {sh::targetNode bo;sh::property
                {sh::path age; sh::datatype xsd::integer;sh::minCount 3;sh::maxCount 3},
                {sh::path title; sh::datatype rdf::langString},
                {sh::path also; sh::datatype xsd::int},
                {sh::path flag; sh::datatype xsd::boolean}
            }.
        }.
        validate(data,policy).
        checkTypes(snapshot(data),pattern(?age:xsd::integer){ bo age ?age. }).
    "#);
    let result = report(&r.observations[0]);
    assert_eq!(result.results.len(), 2);
    assert!(
        result
            .results
            .iter()
            .all(|x| x.component.ends_with("DatatypeConstraintComponent"))
    );
    let values = rows(&r.observations[1]);
    assert_eq!(values.keys.len(), 3);
    assert_eq!(values.unproven().len(), 1);
    assert_eq!(values.unproven().first().unwrap().status, Status::Refuted);
}

#[test]
fn a_route_is_a_witness_but_not_a_second_value() {
    let r = run(r#"
        g = graph { a {p b,c}. b q d. c q d. d link a. a link d. }.
        validate(g,graph {s {sh::targetNode a;sh::property
            {sh::path [p,q]; sh::maxCount 1; sh::hasValue d},
            {sh::path {sh::inversePath [link,link]}; sh::hasValue a},
            {sh::path {sh::oneOrMorePath link}; sh::minCount 2; sh::maxCount 2},
            {sh::path {sh::alternativePath [p,link]}; sh::minCount 4}
        }.}).
    "#);
    let result = report(&r.observations[0]);
    assert_eq!(result.results.len(), 1);
    assert_eq!(result.results[0].count, Some(3));
    assert_eq!(
        result.results[0].path_text.as_deref(),
        Some("(<urn:test:p>|<urn:test:link>)")
    );
}

#[test]
fn validation_report_graph_preserves_the_path_description_and_source_blank_identity() {
    let r = run(r#"
      policy = graph { s {sh::targetNode bo; sh::property {
          sh::path [employer,{sh::inversePath residesAt}]; sh::minCount 1
      }}. }.
      report = validate(graph {},policy).
      paths = pattern(?s,?p) {
         ?i {sh::sourceShape ?s; sh::resultPath ?p}.
         ?p {rdf::first employer; rdf::rest ?rest}.
         ?rest rdf::first ?op. ?op sh::inversePath residesAt.
      }.
      match(snapshot(reportGraph(report) | policy),paths & pattern(?s,?p){ ?s sh::path ?p. }).
    "#);
    assert_eq!(rows(&r.observations[0]).keys.len(), 1);
}

#[test]
fn named_type_expressions_and_parameters_respect_lexical_scope() {
    // No default vocabulary is required for pure type expressions.
    let pure = Program::link(
        Source::new(
            "pure.ebo",
            r#"
        Age: Type = Int.
        NumberOrFlag = Int | Bool.
        wrap(a: Type): Type = a | String.
        Choice = wrap(Int).
        number: NumberOrFlag = 5.
        name: Choice = "Ada".
        copy(x: Age): Age = x.
        copy(number).
    "#,
        ),
        deny,
    )
    .unwrap();
    let report = Engine::new(&pure, &mut deny).run_checked(None).unwrap();
    assert!(matches!(
        report.observations.as_slice(),
        [Value::Integer(5)]
    ));
    assert!(report.checks.iter().any(|c| c.expected == "(Int | String)"));
    assert_eq!(failure("N = Int | Bool. x:N = \"5\".").code, "T001");
    let r = run(r#"
        Int = ::Worker.
        g = graph { bo: Worker. cy: ::Int. }.
        p: Type = Int.
        checkTypes(g,bo,p).
        checkTypes(g,cy,::Int).
        use(Int: Type, x: Int): Int = x.
        use(String,"yes").
    "#);
    assert!(matches!(&r.observations[2],Value::String(x) if x=="yes"));
    assert!(
        r.observations[..2]
            .iter()
            .all(|v| matches!(v,Value::Check(c) if c.status==Status::Established))
    );
}

#[test]
fn structural_contracts_distinguish_cardinality_from_unknown_membership() {
    let r = run(r#"
        g = graph {
          bo { contact west, east; email "bo"; active true }.
          cy contact lab. west: Company. east: Company.
        }.
        checkTypes(g,bo,{contact: Company+; active: Bool; email:String?; extra: Term*}).
        checkTypes(g,bo,{contact: Company?}).
        checkTypes(g,cy,{contact: Company}).
        checkTypes(g,cy,{contact: Company; email: String}).
        checkTypes(g,cy,{contact: Company} | {contact: IRI}).
        checkTypes(g,cy,{contact: Company} & {email: String}).
        checkTypes(g,"01"^^xsd::integer, Int).
        checkTypes(g,"false"^^xsd::boolean, xsd::boolean).
        checkTypes(g,"256"^^xsd::unsignedByte, xsd::unsignedByte).
        {email:String; contact:IRI} <: {email:Term?}.
        {email:String?} <: {email:String}.
        {email:String*} <: {email:String+}.
        (Int -> Term) <: (Term -> Int).
    "#);
    use Status::*;
    let statuses = r.observations[..9]
        .iter()
        .map(|v| match v {
            Value::Check(c) => c.status,
            _ => panic!(),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        [
            Established,
            Refuted,
            Unknown,
            Refuted,
            Established,
            Refuted,
            Established,
            Established,
            Refuted
        ]
    );
    assert!(matches!(
        r.observations[9..],
        [
            Value::Bool(true),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false)
        ]
    ));
}

#[test]
fn graph_free_diagnostics_cover_unused_signatures_and_malformed_contracts() {
    for (src, code) in [
        ("f(x:Int):Bool=x.", "T001"),
        ("p = pattern(?v: 23){ bo employer ?v. }.", "T003"),
        ("p = pattern(?v: xsd::missing){ bo employer ?v. }.", "T003"),
        ("bad: {email:String;::email:Int} = bo.", "T003"),
        ("bad: Person = false.", "T001"),
        ("Alias:Type=Int. x:Alias=false.", "T001"),
        ("T=Bool|Int. x:T=\"text\".", "T001"),
        ("number(i:Bool|Int)=i. number(\"7\").", "T001"),
        ("x:xsd::unsignedByte = \"256\"^^xsd::unsignedByte.", "T001"),
        ("bad: at(9,Person) = bo.", "T001"),
        ("bad: at(9) = bo.", "T003"),
        ("p=pattern(?x: at(g, Person)){q candidate ?x.}.", "T003"),
        ("bad=validate(3,true).", "T001"),
        ("bad=match(graph {}, graph {}).", "T001"),
        ("bad=canonicalize(7).", "T001"),
        ("bad=reportGraph(graph {}).", "T001"),
    ] {
        let p = entry(&format!("data=load(\"missing.ttl\"). {src}"));
        let types = ebo_runtime::static_check::analyze(&p);
        assert!(
            types.diagnostics.iter().any(|(_, d)| d.code == code),
            "{src}"
        );
        let err = Engine::new(&p, &mut deny).run(None).err().unwrap();
        assert_eq!(err.code, code, "{src}");
    }
    assert_eq!(failure("x:Person=bo.").code, "T002");
    assert_eq!(
        failure("bad = match(snapshot(graph { a p b. }),pattern(?x: Int -> Int){ ?x p b. }).").code,
        "T003"
    );
}

#[test]
fn implicit_class_targets_retain_both_type_routes_and_the_data_witness() {
    let r = run(r#"
        shapes=graph {
            Check rdfs::subClassOf sh::NodeShape.
            DomainType rdfs::subClassOf rdfs::Class.
            Staff: Check,DomainType.
        }.
        validate(graph { bo: Junior. Junior rdfs::subClassOf Staff. },shapes).
    "#);
    let t = &report(&r.observations[0]).targets;
    assert_eq!(t.len(), 1);
    assert!(t[0].conforms);
    assert_eq!(t[0].focus.text(), "urn:test:bo");
    assert_eq!(t[0].selection.assertions().len(), 4);
    assert_eq!(t[0].evidence.assertions().len(), 2);
    assert_eq!(
        failure(
            "validate(graph {},graph { Check rdfs::subClassOf sh::PropertyShape. s: Check. })."
        )
        .code,
        "V001"
    );
}

#[test]
fn graph_free_call_shapes_use_the_evaluators_arity_and_label_rules() {
    for (src, code) in [
        ("validate().", "P001"),
        ("validate(graph {}).", "T001"),
        ("match(graph {},graph {},odd:1).", "P001"),
        ("snapshot(graph {},infer:none,infer:owlRL).", "R003"),
        ("checkTypes(graph {}).", "P001"),
        ("f(x:Bool):Int = x + 3.", "T001"),
        ("wrong: Int = false + 7.", "T001"),
    ] {
        let p = entry(src);
        let types = ebo_runtime::static_check::analyze(&p);
        assert_eq!(types.diagnostics.first().unwrap().1.code, code, "{src}");
        let err = Engine::new(&p, &mut deny).run(None).err().unwrap();
        assert_eq!(err.code, code, "{src}");
    }
}

#[test]
fn cache_keeps_transitive_promises_without_leaking_unrelated_evidence() {
    let p = entry(
        r#"
        g = load("staff.ttl").
        ctx = snapshot(g).
        policy = graph { s { sh::targetNode bo; sh::property { sh::path email; sh::minCount 1 } }. }.
        keep(x, y) = y.
        identity: at(ctx, Staff) = bo.
        good = [identity, identity].
        unrelated: Int = 17.
        missing = keep(checkTypes(ctx,identity,Manager), 5).
        bad = keep(validate(ctx,policy), 6).
        hidden = [bad].
        filtered = keep(match(ctx,pattern(?r:Manager){ ?r:Staff. }),7).
    "#,
    );
    let mut reads = 0;
    let mut load = |_: &str, path: &str| {
        reads += 1;
        Ok(Source::new(path, "<urn:test:bo> a <urn:test:Staff> ."))
    };
    let mut engine = Engine::new(&p, &mut load);
    let all = engine.run(None).unwrap();
    assert_eq!(all.checks.len(), 2);
    for (name, code) in [
        ("hidden", "V004"),
        ("missing", "E004"),
        ("filtered", "E004"),
    ] {
        let e = engine.run_checked(Some(name)).err().unwrap();
        assert_eq!(e.code, code);
        engine.run(Some(name)).unwrap();
    }
    let issued = engine.run_checked(Some("good")).unwrap();
    assert_eq!(issued.checks.len(), 1);
    assert_eq!(issued.checks[0].variable, "identity");
    assert_eq!(
        engine.run_checked(Some("unrelated")).unwrap().checks[0].variable,
        "unrelated"
    );
    assert_eq!(reads, 1);
}

#[test]
fn rdf_results_keep_declared_messages_and_avoid_leaking_other_shape_lists() {
    let r = run(r#"
        policy=graph { s { sh::targetNode cy; sh::in [bo,di]; sh::message "For reviewers"@en,"Pour les évaluateurs"@fr } . }.
        issues=validate(graph {},policy).
        ctx=snapshot(reportGraph(issues)).
        match(ctx,pattern(?m){ ?i sh::resultMessage ?m. }).
        match(ctx,pattern(?cell){ ?cell rdf::first ?v. }).
    "#);
    let statements = rows(&r.observations[0]);
    let actual = statements
        .keys
        .keys()
        .map(|k| k[0].text())
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [r#""For reviewers"@en"#, r#""Pour les évaluateurs"@fr"#]
    );
    assert!(rows(&r.observations[1]).keys.is_empty());
}

#[test]
fn evaluation_limits_are_diagnostics_even_with_empty_targets() {
    let mut src = String::from("T0=Int|Bool. ");
    for i in 0..16 {
        src.push_str(&format!("T{}=T{i}|T{i}. ", i + 1));
    }
    assert_eq!(failure(&src).code, "T003");
    let chain = (0..34)
        .map(|i| format!("s{i} sh::node s{}. ", i + 1))
        .collect::<String>();
    let err = failure(&format!("validate(graph {{}},graph {{ {chain} }})."));
    assert_eq!(err.code, "V003");
    let expr = "equivalent(load(\"absent.ttl\"), identity, finalBit).";
    let analysis = ebo_runtime::static_check::analyze(&entry(expr));
    assert!(analysis.diagnostics.is_empty() && !analysis.deferred.is_empty());
    assert_eq!(failure(expr).code, "I003");
}
