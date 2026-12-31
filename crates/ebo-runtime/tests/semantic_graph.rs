#[path = "semantic_graph/replay.rs"]
mod replay;

use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};
use oxrdf::{Term, Triple};
use std::collections::HashSet;

fn link(source: &str, dep: &str) -> Program {
    Program::link(Source::new("main", source), |_, path| {
        assert_eq!(path, "src::math");
        Ok(Source::new("math", dep))
    })
    .unwrap()
}
fn graph(p: &Program) -> Vec<Triple> {
    ebo_runtime::static_check::semantic_graph(p)
}
fn objects(rows: &[Triple], predicate: &str) -> Vec<Term> {
    rows.iter()
        .filter(|t| t.predicate.as_str() == format!("urn:ebo:semantic:v1:{predicate}"))
        .map(|t| t.object.clone())
        .collect()
}

#[test]
fn linked_program_is_queryable_without_running_its_functions() {
    let src = r#"...std::prelude.
...std::logic::prelude.
{ map } = std::collections.
pub twiceViaImport(x: Int): Int = src::math::twice(x).
pub nested(x) = map(y => y + x, [1,2]).
pub loop(xs) = [x + 1 for x in xs if x > 0].
pub pick(a, key) = a::(key).
result = reflect(src, semantic: true)."#;
    let dep = "...std::prelude. pub twice(x: Int): Int = x + x.";
    let p = link(src, dep);
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    let Value::Graph(g) = engine
        .run_checked(Some("result"))
        .unwrap()
        .values
        .pop()
        .unwrap()
        .1
    else {
        panic!()
    };
    let rows = graph(&p);
    assert_eq!(
        g.dataset.triple_count(),
        rows.iter().collect::<HashSet<_>>().len()
    );
    for t in &rows {
        assert!(g.dataset.default_graph().contains(t.as_ref()));
    }
    assert!(objects(&rows, "source").contains(&Term::Literal(src.into())));
    assert_eq!(objects(&rows, "imports").len(), 1);
    assert_eq!(objects(&rows, "captures").len(), 1);
    assert!(objects(&rows, "returns").contains(&Term::Literal("Int".into())));
    for role in [
        "generator",
        "guard",
        "key",
        "argument",
        "body",
        "annotation",
        "iterable",
    ] {
        assert!(!objects(&rows, role).is_empty(), "{role}");
    }
    let callees = objects(&rows, "calleeBinding");
    let is_twice = rows
        .iter()
        .find(|t| {
            t.predicate.as_str().ends_with(":name") && t.object == Term::Literal("twice".into())
        })
        .unwrap();
    assert!(rows.iter().any(|t| t.subject == is_twice.subject
        && t.predicate.as_str().ends_with(":declaration")
        && callees.contains(&t.object)));
    assert_eq!(rows, graph(&p));
    let other = link(src, &dep.replace("x + x", "x * 2"));
    assert_ne!(objects(&rows, "entry"), objects(&graph(&other), "entry"));
}

#[test]
fn all_source_nodes_have_exact_spans_and_closed_local_edges() {
    let mut checked = 0;
    let mut audit = std::collections::BTreeMap::new();
    let mut replay = std::env::var_os("EBO_SEMANTIC_REPLAY").map(|_| replay::Replay::new());
    let source = include_str!("../../../docs/semantic.ebo");
    link(source, "");
    let ontology = ebo_data::Dataset::parse(source).unwrap();
    assert_eq!(ontology.default_graph().triples().len(), 0);
    let name = oxrdf::NamedNode::new("urn:ebo:semantic:v1:ontology").unwrap();
    let vocabulary = ontology.graph(&name.into()).unwrap();
    assert_eq!(vocabulary.triples().len(), 1108);
    let schema: HashSet<_> = vocabulary
        .triples()
        .map(|t| t.subject.into_owned())
        .collect();
    assert_eq!(ontology.triple_count(), 1108);
    let root = std::path::Path::new("../../examples")
        .canonicalize()
        .unwrap();
    let mut files = vec![root.clone()];
    let mut skipped = 0;
    let mut total = 0;
    let mut coverage = std::collections::BTreeMap::<String, usize>::new();
    let mut refinements = std::collections::BTreeMap::<String, usize>::new();
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "ebo") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        let linked = Program::link(Source::new(path.to_string_lossy(), src), |from, request| {
            let import = request
                .strip_prefix("src::")
                .or_else(|| request.strip_prefix("project::"))
                .map(|s| format!("{s}.ebo"))
                .unwrap_or_else(|| request.to_owned());
            let file = std::path::Path::new(from)
                .parent()
                .unwrap()
                .join(import)
                .canonicalize()
                .map_err(|e| e.to_string())?;
            if !file.starts_with(&root) || file.extension().is_none_or(|ext| ext != "ebo") {
                return Err("external".into());
            }
            Ok(Source::new(
                file.to_string_lossy(),
                std::fs::read_to_string(&file).map_err(|e| e.to_string())?,
            ))
        });
        let Ok(p) = linked else {
            assert!(
                path.starts_with(root.join("invalid")) || path.ends_with("queries/remote.ebo"),
                "unexpected failure at {}: {}",
                path.display(),
                linked.as_ref().err().unwrap()
            );
            eprintln!(
                "skipped {} {}",
                path.strip_prefix(&root).unwrap().display(),
                linked.err().unwrap().code
            );
            skipped += 1;
            continue;
        };
        let rows = graph(&p);
        if let Some(checker) = &mut replay {
            checker.check(&path, &rows);
        }
        let nodes: Vec<_> = p
            .files()
            .into_iter()
            .flat_map(|m| p.module(m).root.descendants())
            .collect();
        let count = nodes.len();
        total += count;
        for (pred, start) in [("start", true), ("end", false)] {
            let offsets = objects(&rows, pred);
            for (value, n) in offsets.iter().zip(&nodes) {
                let r = n.text_range();
                let byte = u32::from(if start { r.start() } else { r.end() });
                assert_eq!(value, &Term::Literal((byte as i64).into()));
            }
        }
        assert_eq!(objects(&rows, "start").len(), count);
        assert_eq!(objects(&rows, "end").len(), count);
        let calls: HashSet<_> = rows
            .iter()
            .filter(|t| {
                matches!(&t.object,Term::NamedNode(kind) if kind.as_str()=="urn:ebo:syntax:Call")
                    && t.predicate.as_str() == "urn:ebo:syntax:kind"
            })
            .map(|t| &t.subject)
            .collect();
        let definitions: HashSet<_> = rows
            .iter()
            .filter(|t| {
                let Term::NamedNode(kind) = &t.object else {
                    return false;
                };
                t.predicate == oxrdf::vocab::rdf::TYPE
                    && matches!(
                        kind.as_str(),
                        "urn:ebo:semantic:v1:Function" | "urn:ebo:semantic:v1:Value"
                    )
            })
            .map(|t| &t.subject)
            .collect();
        let types: HashSet<_> = rows
            .iter()
            .filter(|t| {
                matches!(
                    t.predicate.as_str(),
                    "urn:ebo:semantic:v1:scheme" | "urn:ebo:semantic:v1:partialType"
                )
            })
            .map(|t| &t.subject)
            .collect();
        assert_eq!(types, definitions);
        let type_shapes: HashSet<_> = rows
            .iter()
            .filter(|t| t.predicate.as_str() == "urn:ebo:semantic:v1:typeShape")
            .map(|t| &t.object)
            .collect();
        let mut supplied = HashSet::new();
        for t in &rows {
            if let Some(key) = t.predicate.as_str().strip_prefix("urn:ebo:semantic:v1:") {
                match key {
                    "dependsOnInput" => {
                        supplied.insert(&t.subject);
                    }
                    "constraintStatus" => {
                        let Term::NamedNode(status) = &t.object else {
                            panic!("invalid constraint status {t}")
                        };
                        *refinements
                            .entry(format!(
                                "constraint {}",
                                status.as_str().rsplit(':').next().unwrap()
                            ))
                            .or_default() += 1;
                    }
                    "shapeStatus" => {
                        if !matches!(&t.subject, oxrdf::NamedOrBlankNode::NamedNode(s) if type_shapes.contains(&Term::NamedNode(s.clone())))
                        {
                            continue;
                        }
                        let Term::NamedNode(status) = &t.object else {
                            panic!("invalid status {t}")
                        };
                        *refinements
                            .entry(format!(
                                "shape {}",
                                status.as_str().rsplit(':').next().unwrap()
                            ))
                            .or_default() += 1;
                    }
                    "drawCase"
                    | "callContext"
                    | "effectParameter"
                    | "contextParameter"
                    | "callbackBinding"
                    | "maskedScores"
                    | "selectionConstraint"
                    | "requiredType"
                    | "lastAxisOf"
                    | "operatorConstraint"
                    | "applicableCase"
                    | "kindInput"
                    | "typeArgument"
                    | "denotesType"
                    | "rowTail"
                    | "requiresField"
                    | "fieldAccess"
                    | "outputColumn"
                    | "conditionParameter"
                    | "sizeParameter"
                    | "requiredKey"
                    | "valueRule"
                    | "keyParameter"
                    | "indexedSlot"
                    | "selectedBranch"
                    | "endpointType"
                    | "parameterTree"
                    | "computeType"
                    | "usesShape"
                    | "selectorParameter"
                    | "constantIndex"
                    | "fixedIndex"
                    | "callsParameter"
                    | "callSignature"
                    | "mergeRow"
                    | "conditionalScheme"
                    | "requiresCapture"
                    | "localResult"
                    | "inputConstraint"
                    | "lexicalInput"
                    | "sourceConstraint"
                    | "mapSlot"
                    | "requiredIri"
                    | "constrainedBy"
                    | "mappedFrom"
                    | "headerSource"
                    | "keyedBy"
                    | "rowSource"
                    | "columnsOf" => {
                        *refinements.entry(key.into()).or_default() += 1;
                    }
                    _ => (),
                }
            }
            if matches!(
                t.predicate.as_str(),
                "urn:ebo:semantic:v1:returns" | "urn:ebo:semantic:v1:valueType"
            ) {
                *coverage.entry("coarse result".into()).or_default() += 1;
            }
        }
        *refinements
            .entry("bindings depending on supplied inputs".into())
            .or_default() += supplied.len();
        if std::env::var_os("EBO_SEMANTIC_AUDIT").is_some() {
            let mut data = std::collections::BTreeMap::<
                String,
                std::collections::BTreeMap<String, Vec<String>>,
            >::new();
            for t in &rows {
                let key = t.predicate.as_str().rsplit(':').next().unwrap();
                if !matches!(
                    key,
                    "typeStatus"
                        | "effectStatus"
                        | "targetStatus"
                        | "typeReason"
                        | "effectReason"
                        | "possibleTarget"
                        | "unknownEffectAt"
                        | "operation"
                        | "nativeResultContract"
                        | "effectContract"
                        | "signatureText"
                        | "returns"
                        | "valueType"
                        | "name"
                        | "mayEffect"
                        | "mayInvokeCallback"
                        | "dispatchReason"
                        | "dependsOnInput"
                        | "valueRule"
                        | "callContext"
                        | "effectParameter"
                        | "operatorConstraint"
                        | "localResult"
                        | "inputConstraint"
                        | "conditionalSignature"
                        | "requiresCapture"
                        | "deferredCheck"
                ) {
                    continue;
                }
                if !definitions.contains(&t.subject) && !calls.contains(&t.subject) {
                    continue;
                }
                let val = match &t.object {
                    Term::NamedNode(n) => n.as_str().rsplit(':').next().unwrap().to_owned(),
                    Term::Literal(v) => v.value().to_owned(),
                    _ => continue,
                };
                data.entry(format!(
                    "{}:{}",
                    if definitions.contains(&t.subject) {
                        "binding"
                    } else {
                        "call"
                    },
                    t.subject
                        .to_string()
                        .rsplit(':')
                        .next()
                        .unwrap()
                        .trim_end_matches('>')
                ))
                .or_default()
                .entry(key.into())
                .or_default()
                .push(val);
            }
            // RDF objects for a predicate are unordered. Rule firing order
            // must not affect the byte representation of a repeat audit.
            for values in data.values_mut().flat_map(|row| row.values_mut()) {
                values.sort_unstable();
            }
            audit.insert(
                path.strip_prefix(&root).unwrap().display().to_string(),
                (
                    ebo_modules::content_id(p.module(0).source.text().as_bytes()),
                    data,
                ),
            );
        }
        for (field, sites) in [
            ("typeStatus", &definitions),
            ("targetStatus", &calls),
            ("effectStatus", &calls),
        ] {
            let pred = format!("urn:ebo:semantic:v1:{field}");
            let mut reported = HashSet::new();
            for t in rows
                .iter()
                .filter(|t| t.predicate.as_str() == pred && sites.contains(&t.subject))
            {
                assert!(reported.insert(&t.subject), "duplicate {field} at {t}");
                let Term::NamedNode(status) = &t.object else {
                    panic!("invalid status {t}")
                };
                *coverage
                    .entry(format!(
                        "{field} {}",
                        status.as_str().rsplit(':').next().unwrap()
                    ))
                    .or_default() += 1;
            }
            assert_eq!(&reported, sites, "incomplete {field} in {}", path.display());
        }
        let subjects: HashSet<_> = rows.iter().map(|t| &t.subject).collect();
        for t in &rows {
            if t.predicate != oxrdf::vocab::rdf::TYPE {
                assert!(
                    schema.contains(&oxrdf::NamedOrBlankNode::from(t.predicate.clone())),
                    "{t}"
                );
            }
            if let Term::NamedNode(n) = &t.object
                && n.as_str().starts_with("urn:ebo:semantic:v1:program:")
            {
                assert!(
                    subjects.contains(&oxrdf::NamedOrBlankNode::from(n.clone())),
                    "{t}"
                );
            }
        }
        checked += 1;
    }
    eprintln!(
        "checked {checked} examples, {total} occurrences, skipped {skipped} that did not link locally"
    );
    eprintln!("linked occurrence coverage {coverage:?}");
    eprintln!("linked refinements {refinements:?}");
    if let Some(checker) = replay {
        eprintln!("replayed Ebo conclusions {:?}", checker.counts);
    }
    if let Some(file) = std::env::var_os("EBO_SEMANTIC_AUDIT") {
        std::fs::write(file, serde_json::to_vec_pretty(&audit).unwrap()).unwrap();
    }
    // The tracked corpus has 182 linkable programs. Also inspect any local
    // examples. The paired audit checks exact file digests and site sets.
    assert!(checked >= 182);
    assert_eq!(skipped, 9);
}

#[test]
fn semantic_guide_queries_run_offline() {
    let guide = include_str!("../../../docs/semantic.md");
    let mut checked = 0;
    for (i, block) in guide.split("```ebo\n").skip(1).enumerate() {
        let (source, _) = block.split_once("\n```").expect("unterminated example");
        let p = Program::link(Source::new("query.ebo", source), |_, path| {
            let content = match path {
                "src::semantic" => include_str!("../../../docs/semantic.ebo"),
                "semantic-rules.ebo" => include_str!("../../../docs/semantic-rules.ebo"),
                other => panic!("unexpected import {other}"),
            };
            Ok(Source::new(path, content))
        })
        .unwrap_or_else(|err| panic!("guide example {} failed to link: {err}", i + 1));
        let mut deny = |_: &str, _: &str| panic!("unexpected read in example {}", i + 1);
        let mut engine = Engine::new(&p, &mut deny);
        let result = engine
            .run_checked(Some("result"))
            .unwrap_or_else(|err| panic!("guide example {} failed: {err}", i + 1));
        assert!(
            matches!(result.values[0].1, Value::Bool(true)),
            "guide example {}",
            i + 1
        );
        checked += 1;
    }
    assert!(checked >= 8);
}

#[test]
fn query_distinguishes_captured_and_shadowed_parameters() {
    let src = r#"...std::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{ map, count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.
pub outer(x) = map(y => x + y, [1]).
pub shadow(x) = map(x => x + 1, [2]).
g = snapshot(reflect(src, semantic: true)).
captures = match(g, pattern(?fn, ?param) { ?fn e::captures ?param. }).
result = count(rowRecords(captures)) == 1."#;
    let p = link(src, "");
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    let v = engine.run_checked(Some("result")).unwrap();
    assert!(matches!(v.values[0].1, Value::Bool(true)));
}

#[test]
fn reconstitute_two_sources_from_rdf_and_relink() {
    let original = link(
        "# π\n...std::prelude. result = src::math::twice(21) == 42.",
        "...std::prelude. pub twice(n) = n * 2.\n",
    );
    let rows = graph(&original);
    let source_at = |rel: &str| {
        let [Term::NamedNode(id)] = &objects(&rows, rel)[..] else {
            panic!("missing {rel}")
        };
        rows.iter()
            .find_map(|t| {
                if t.subject == oxrdf::NamedOrBlankNode::from(id.clone())
                    && t.predicate.as_str() == "urn:ebo:semantic:v1:source"
                    && let Term::Literal(value) = &t.object
                {
                    Some(value.value())
                } else {
                    None
                }
            })
            .unwrap()
    };
    let restored = link(source_at("entry"), source_at("destination"));
    assert_eq!(graph(&restored), rows);
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&restored, &mut deny);
    assert!(matches!(
        engine.run_checked(Some("result")).unwrap().values[0].1,
        Value::Bool(true)
    ));
}

#[test]
fn rdf_names_are_distinct_from_program_bindings() {
    let p = link(
        "...std::prelude. :: = <urn:test:>. pub x = 1. pub data = graph { x p y. }.",
        "",
    );
    let rows = graph(&p);
    let [Term::NamedNode(subject)] = &objects(&rows, "subject")[..] else {
        panic!("missing subject")
    };
    assert!(rows.iter().any(
        |t| t.subject == oxrdf::NamedOrBlankNode::from(subject.clone())
            && t.predicate.as_str() == "urn:ebo:syntax:iri"
            && t.object == Term::NamedNode(oxrdf::NamedNode::new("urn:test:x").unwrap())
    ));
    assert_eq!(objects(&rows, "predicate").len(), 1);
    assert_eq!(objects(&rows, "object").len(), 1);
}

fn query(body: &str, pattern: &str, count: usize) {
    let code = format!(
        r#"...std::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{{ rowRecords }} = std::collections.
e:: = <urn:ebo:semantic:v1:>.
s:: = <urn:ebo:syntax:>.
{body}
g = snapshot(reflect(src, semantic: true)).
hits = match(g, pattern(?hit) {{ {pattern} }}).
result = std::collections::count(rowRecords(hits)) == {count}."#
    );
    let p = link(&code, "");
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    let v = engine.run_checked(Some("result")).unwrap();
    assert!(matches!(v.values[0].1, Value::Bool(true)), "{pattern}");
}

#[test]
fn shared_type_variables_and_higher_order_constraints() {
    let source = "pub keep(x) = x. pub invoke(f,x) = f(x).";
    query(
        source,
        r#"?b { e::name "keep"; e::scheme ?hit }. ?hit { e::typeSlot ?arg; e::resultType ?t }. ?arg e::slotType ?t."#,
        1,
    );
    query(
        source,
        r#"?b { e::name "invoke"; e::scheme ?hit }. ?hit { e::typeSlot ?first, ?second; e::resultType ?resultType }. ?first { e::position 0; e::slotType ?fn }. ?second { e::position 1; e::slotType ?arg }. ?fn { e::resultType ?resultType; e::typeSlot ?input }. ?input e::slotType ?arg."#,
        1,
    );
    query(
        source,
        "?hit { e::dispatch e::Dynamic; e::dispatchReason e::CallerSupplied; e::targetStatus e::Unknown; e::effectStatus e::Unknown }.",
        1,
    );
}
#[test]
fn indirect_effects_and_open_targets() {
    let source = r#"pub reader(path) = load(path).
pub keep(x) = x.
pub invoke(f,x) = f(x).
pub wrapper(flag,path) = invoke(if(flag,reader,keep),path).
pub unused(path) = { lazy = load(path). path }."#;
    query(
        source,
        "?call { e::targetStatus e::OpenSet; e::possibleTarget ?hit }.",
        2,
    );
    query(
        source,
        r#"?b { e::name "wrapper"; e::declaration ?hit }. ?hit { e::mayEffect ?effect; e::effectStatus e::OpenSet }. ?effect e::operation "load"."#,
        1,
    );
    query(
        source,
        r#"?b { e::name "unused"; e::declaration ?hit }. ?hit e::mayEffect ?effect."#,
        0,
    );
    query(source, "?hit e::whenTrue ?condition.", 1);
}
#[test]
fn unsupported_types_retain_evidence() {
    query(
        "pub mixed() = [1,true].",
        r#"?hit { e::name "mixed"; e::typeStatus e::Inferred; e::signatureText "() -> List[Int, Bool]" }."#,
        1,
    );
    query(
        "pub bad() = [1,count(17)].",
        r#"?hit { e::name "bad"; e::typeStatus e::Unknown; e::typeReason ?why }."#,
        1,
    );
}

#[test]
fn trace_records_only_executed_reads_and_keeps_static_alternatives() {
    let p = link(
        r#"...std::prelude.
...std::rdf::prelude.
pub readIt(path) = load(path).
pub skipIt(path) = graph {}.
pub visit(f,path) = f(path).
yes = visit(readIt,"sample").
no = visit(skipIt,"sample")."#,
        "",
    );
    for (entry, expected, success) in [
        ("no", "skipIt", true),
        ("yes", "readIt", true),
        ("yes", "readIt", false),
    ] {
        let mut read = |_: &str, _: &str| {
            if success {
                Ok(Source::new("sample", "<urn:a> <urn:b> <urn:c> ."))
            } else {
                Err("denied".into())
            }
        };
        let mut engine = Engine::new(&p, &mut read);
        engine.begin_semantic_trace(1000);
        let result = engine.run_checked(Some(entry));
        assert_eq!(
            result.is_ok(),
            success,
            "{entry} {:?}",
            result.as_ref().err()
        );
        let rows = engine
            .take_semantic_trace(oxrdf::NamedNode::new("urn:test:run").unwrap())
            .unwrap();
        let reads = objects(&rows, "readSucceeded");
        if entry == "yes" {
            assert_eq!(reads, vec![Term::Literal(success.into())]);
        } else {
            assert!(reads.is_empty())
        }
        let targets = objects(&rows, "observedTarget");
        for t in &rows {
            if t.predicate.as_str().ends_with(":name")
                && ["readIt", "skipIt"]
                    .iter()
                    .any(|&key| t.object == Term::Literal(key.into()))
            {
                let oxrdf::NamedOrBlankNode::NamedNode(id) = &t.subject else {
                    panic!()
                };
                assert_eq!(
                    targets.contains(&Term::NamedNode(id.clone())),
                    t.object == Term::Literal(expected.into())
                );
            }
        }
        assert!(!objects(&rows, "observedType").is_empty());
        assert!(objects(&rows, "operation").contains(&Term::Literal("load".into())));
        assert_eq!(objects(&rows, "omitted"), vec![Term::Literal(0_i64.into())]);
    }
}

#[test]
fn bounded_traces_do_not_force_or_change_results() {
    let p = link("...std::prelude. result = true.", "");
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&p, &mut deny);
    engine.begin_semantic_trace(0);
    assert!(matches!(
        engine.run_checked(Some("result")).unwrap().values[0].1,
        Value::Bool(true)
    ));
    let rows = engine
        .take_semantic_trace(oxrdf::NamedNode::new("urn:test:bounded").unwrap())
        .unwrap();
    assert!(objects(&rows, "event").is_empty());
    assert_ne!(objects(&rows, "omitted"), vec![Term::Literal(0_i64.into())]);
}
#[test]
fn partial_application_defers_effects() {
    let src = r#"pub later(f)(arg) = f(arg).
pub reader(path) = load(path).
pub first = later(reader).
pub second = first("file")."#;
    query(
        src,
        r#"?b { e::name "first"; e::declaration ?hit }. ?hit e::mayEffect ?site."#,
        0,
    );
    query(
        src,
        r#"?b { e::name "second"; e::declaration ?hit }. ?hit e::mayEffect ?site. ?site e::operation "load"."#,
        1,
    );
    query(
        src,
        r#"?b { e::name "later"; e::scheme ?hit }. ?hit e::resultType ?inner. ?inner e::resultType ?out."#,
        1,
    );
}

#[test]
fn tracing_preserves_compact_arithmetic_and_lambda_programs() {
    let p = link(
        "...std::prelude. { map } = std::collections. result = map(x => x + 1,[1,2])[1] == 3.",
        "",
    );
    for trace in [false, true] {
        let mut deny = |_: &str, _: &str| panic!("unexpected read");
        let mut engine = Engine::new(&p, &mut deny);
        if trace {
            engine.begin_semantic_trace(1000);
        }
        assert!(matches!(
            engine.run_checked(Some("result")).unwrap().values[0].1,
            Value::Bool(true)
        ));
    }
}

#[test]
fn callback_and_computed_key_uncertainty() {
    let source = r#"{ map } = std::collections.
pub reader(path) = load(path).
pub keep(x) = x.
pub runAll(paths) = map(reader,paths).
pub choose(table,key,x) = table::(key)(x)."#;
    query(
        source,
        r#"?hit { e::mayInvokeCallback ?fn; e::mayEffect ?site }. ?site e::operation "load"."#,
        1,
    );
    query(
        source,
        "?hit { e::dispatchReason e::ComputedMember; e::targetStatus e::Unknown; e::effectStatus e::Unknown }.",
        1,
    );
}

#[test]
fn failed_inference_keeps_written_and_unknown_parameters() {
    query(
        "pub mixed(x:Int,y) = [x,count(17)].",
        r#"?b { e::name "mixed"; e::partialType ?hit }. ?hit { e::typeSlot ?a, ?bslot; e::resultType ?out }. ?a { e::position 0; e::slotType ?int }. ?int { e::constructor "Int"; e::declaredConstraint ?constraint }. ?bslot { e::position 1; e::slotType ?other }. ?other e::origin ?param. ?out e::constructor "List"."#,
        1,
    );
}

#[test]
fn local_operations_preserve_host_and_callback_effects() {
    let src = r#"pub safe = snapshot(graph {}).
pub fromFile = snapshot(load("input")).
pub consume(state,i) = load("input").
pub later = iterate(graph {},2,consume).
pub unknown(f) = iterate(graph {},2,f)."#;
    query(
        src,
        r#"?b { e::name "safe"; e::declaration ?hit }. ?hit e::effectStatus e::NoKnownEffect."#,
        1,
    );
    for name in ["fromFile", "later"] {
        query(
            src,
            &format!(
                r#"?b {{ e::name "{name}"; e::declaration ?hit }}. ?hit e::mayEffect ?site. ?site e::operation "load"."#
            ),
            1,
        );
    }
    query(
        src,
        r#"?b { e::name "unknown"; e::declaration ?hit }. ?hit e::effectStatus e::Unknown."#,
        1,
    );
}

#[test]
fn remote_match_never_inherits_local_query_contract() {
    let src = r#"p = pattern(?v) { <urn:a> <urn:b> ?v. }.
pub localRows = match(graph {},p).
pub remoteRows = match(<https://example.invalid/test>,p).
pub uncertain(srcValue) = match(srcValue,p)."#;
    query(
        src,
        r#"?b { e::name "localRows"; e::declaration ?hit }. ?hit e::effectStatus e::NoKnownEffect."#,
        1,
    );
    query(
        src,
        r#"?b { e::name "remoteRows"; e::declaration ?hit }. ?hit e::mayEffect ?site. ?site e::operation "remoteMatch"."#,
        1,
    );
    query(
        src,
        r#"?b { e::name "uncertain"; e::declaration ?hit }. ?hit e::effectStatus e::OpenSet."#,
        1,
    );
}

#[test]
fn linked_schemes_preserve_inputs_and_result_distinctions() {
    let src = r#"pub tags(p) = pattern(?v) { $p <urn:b> ?v. }.
pub visible(p) = project(tags(p),?v).
pub literal = [1,2][0].
pub dynamic(xs) = count(xs).
pub joined = concat([1],[2]).
pub guarded(x) = require(true,x)."#;
    for (name, ty) in [
        ("tags", "(Term) -> Pattern"),
        ("visible", "(Term) -> Pattern"),
        ("literal", "Int"),
        ("joined", "List(Int)"),
        ("guarded", "(T0) -> T0"),
    ] {
        query(
            src,
            &format!(r#"?hit {{ e::name "{name}"; e::signatureText "{ty}" }}."#),
            1,
        );
    }
    query(
        src,
        r#"?hit { e::name "dynamic"; e::typeStatus e::Inferred; e::signatureText "(T0{count}) -> IfKind(T0{count}, Path, IfSettled(Int, Path), Int)" }."#,
        1,
    );
}

#[test]
fn local_function_named_like_a_native_keeps_its_effect() {
    query(
        r#"pub count(x) = load(x). pub caller = count("path")."#,
        r#"?b { e::name "caller"; e::declaration ?hit }. ?hit e::mayEffect ?site. ?site e::operation "load"."#,
        1,
    );
}

#[test]
fn derivative_constructor_defers_callback_effects() {
    let src = r#"{ gradient } = std::diff.
pub readInput(x) = load("input").
pub deferred = gradient(readInput).
pub immediate = gradient(readInput,1)."#;
    query(
        src,
        r#"?b { e::name "deferred"; e::declaration ?hit }. ?hit e::effectStatus e::NoKnownEffect."#,
        1,
    );
    query(
        src,
        r#"?b { e::name "immediate"; e::declaration ?hit }. ?hit e::mayEffect ?site. ?site e::operation "load"."#,
        1,
    );
}

#[test]
fn native_argument_constraints_and_structural_results() {
    let src = r#"
pub relation(a,b) = rule([[?x,a,?y]], [?x,b,?y]).
pub concrete = relation(<urn:before>,<urn:after>).
pub enough(p,n) = atLeast(p,n,by: ?x,distinct: ?y).
pub wrong(p) = enough(p,"two").
pub point = (x: 1, label: "label", other: true).
pub selected = point::{x,label}.
pub vector = Float64[1,2].
pub reshaped = reshape(vector,[2,1]).
pub mixed = [vector,Int64[1,2]].
"#;
    let src = format!("...std::tensor::prelude.\n{src}");
    for (name, ty) in [
        ("relation", "(RulePart, RulePart) -> Clause"),
        ("concrete", "Clause"),
        ("enough", "(Pattern, Int) -> Pattern"),
        ("selected", "(label: String, x: Int)"),
        ("vector", "DenseTensor(Float64)"),
        ("reshaped", "DenseTensor(Float64)"),
    ] {
        query(
            &src,
            &format!(r#"?hit {{ e::name "{name}"; e::signatureText "{ty}" }}."#),
            1,
        );
    }
    for name in ["wrong", "mixed"] {
        query(
            &src,
            &format!(r#"?hit {{ e::name "{name}"; e::typeStatus e::Unknown }}."#),
            1,
        );
    }
}

#[test]
fn deferred_and_projected_callbacks_keep_host_effects() {
    let src = r#"{ gradient } = std::diff.
...std::tensor::prelude.
{ httpRequest } = std::http.
pub remote(x) = httpRequest("GET",x,[],"").
pub send(x) = remote(x).
pub reader(x) = load("input").
pub wrapped = gradient(reader).
pub applied = wrapped(1).
pub featureSet = { pub data(p) = load("data"). pub plain(p) = 1. }.
pub selected(rows) = featurize(rows,featureSet::{data}).
pub excluded(rows) = featurize(rows,featureSet::{plain}).
pub open(rows,features) = featurize(rows,features)."#;
    for (name, op) in [
        ("send", "httpRequest"),
        ("applied", "load"),
        ("selected", "load"),
    ] {
        query(
            src,
            &format!(
                r#"?b {{ e::name "{name}"; e::declaration ?hit }}. ?hit e::mayEffect ?site. ?site e::operation "{op}"."#
            ),
            1,
        );
    }
    for (name, status) in [
        ("wrapped", "NoKnownEffect"),
        ("excluded", "NoKnownEffect"),
        ("open", "Unknown"),
    ] {
        query(
            src,
            &format!(
                r#"?b {{ e::name "{name}"; e::declaration ?hit }}. ?hit e::effectStatus e::{status}."#
            ),
            1,
        );
    }
}

#[test]
fn native_rules_derive_effects_without_importing_effect_summaries() {
    let source = include_str!("../../../docs/semantic-reasoning.ebo");
    let p = Program::link(Source::new("main", source), |_, path| {
        assert_eq!(path, "src::semantic");
        Ok(Source::new(
            "semantic",
            include_str!("../../../docs/semantic.ebo"),
        ))
    })
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("reflection forced a read");
    let mut engine = Engine::new(&p, &mut deny);
    let v = engine.run_checked(Some("result")).unwrap();
    assert!(matches!(v.values[0].1, Value::Bool(true)));
}

#[test]
fn training_probes_both_callbacks() {
    let src = r#"{ checkTraining } = std::nn.
pub plain(x) = x.
pub effect(x) = load("input").
pub comparison = checkTraining(plain,effect,[1])."#;
    query(
        src,
        r#"?b { e::name "comparison"; e::declaration ?hit }. ?hit e::mayEffect ?site. ?site e::operation "load"."#,
        1,
    );
}

#[test]
fn ebo_replay_matches_compiled_propagation_and_is_sensitive_to_rule_removal() {
    use ebo_runtime::{program::offline_call, view::Data};
    use oxrdf::{NamedNode, NamedOrBlankNode};
    const RULES: &str = include_str!("../../../docs/semantic-rules.ebo");
    let p = link(
        r#"...std::prelude.
...std::rdf::prelude.
pub read(x) = load(x).
pub callReader(x) = read(x).
pub forced = callReader("input").
pub nested = snapshot(forced).
pub higher(f) = f("input").
pub caller(f) = higher(f)."#,
        "",
    );
    let rows = graph(&p);
    let iri = |local: &str| NamedNode::new(format!("urn:ebo:semantic:v1:{local}")).unwrap();
    let summaries: HashSet<_> = rows
        .iter()
        .filter(|r| r.predicate == iri("effectStatus"))
        .map(|r| r.subject.clone())
        .collect();
    let evidence = |r: &Triple| {
        summaries.contains(&r.subject)
            && (r.predicate == iri("mayEffect") || r.predicate == iri("unknownEffectAt"))
    };
    let expected: HashSet<_> = rows.iter().filter(|r| evidence(r)).cloned().collect();
    assert!(expected.iter().any(|r| r.predicate == iri("mayEffect")));
    assert!(
        expected
            .iter()
            .any(|r| r.predicate == iri("unknownEffectAt"))
    );
    // Remove all effect conclusions before asking the independent Ebo engine.
    let data = Value::Graph(
        Data::new(
            "premises".into(),
            ebo_data::Dataset::from_triples(
                rows.iter()
                    .filter(|r| {
                        r.predicate != iri("mayEffect") && r.predicate != iri("unknownEffectAt")
                    })
                    .cloned(),
            ),
        )
        .into(),
    );
    let replay = |source: &str| {
        let Value::Derivation(proof) =
            offline_call(&link(source, ""), "explain", vec![data.clone()]).unwrap()
        else {
            panic!("expected derivation")
        };
        proof
            .rows()
            .map(|[a, b, c]| {
                Triple::new(
                    NamedOrBlankNode::NamedNode((*a).clone()),
                    (*b).clone(),
                    (*c).clone(),
                )
            })
            .filter(evidence)
            .collect::<HashSet<_>>()
    };
    assert_eq!(replay(RULES), expected);
    let weaker = replay(&RULES.replace("propagate(e::invokes, e::mayEffect),", ""));
    assert!(weaker.is_subset(&expected));
    let lost: Vec<_> = expected.difference(&weaker).collect();
    assert!(!lost.is_empty() && lost.iter().all(|t| t.predicate == iri("mayEffect")));
}

#[test]
fn native_contract_links_resolve_and_cover_the_host_namespace() {
    let rules = link(include_str!("../../../docs/semantic-rules.ebo"), "");
    let Value::Graph(data) =
        ebo_runtime::program::offline_call(&rules, "contracts", vec![]).unwrap()
    else {
        panic!("expected native contract graph")
    };
    let entries = data.dataset.default_graph();
    let hosts: HashSet<_> = entries
        .triples()
        .filter(|t| {
            t.predicate.as_str() == "urn:ebo:semantic:v1:effectPolicy"
                && matches!(t.object,oxrdf::TermRef::Literal(l) if l.value()=="host")
        })
        .map(|t| t.subject.into_owned())
        .collect();
    for name in ebo_modules::standard::members("host").unwrap().keys() {
        let iri = oxrdf::NamedNode::new(format!("urn:ebo:semantic:v1:native:{name}")).unwrap();
        assert!(
            hosts.contains(&iri.into()),
            "missing host policy for {name}"
        );
    }
    let p = link(
        r#"...std::prelude.
...std::rdf::prelude.
pub input = load("path").
pub viewOfInput = snapshot(input)."#,
        "",
    );
    let links = objects(&graph(&p), "nativeContract");
    let subjects: HashSet<_> = entries.triples().map(|t| t.subject.into_owned()).collect();
    assert!(links.len() >= 4);
    for obj in links {
        let Term::NamedNode(id) = obj else {
            panic!("expected native identity")
        };
        assert!(subjects.contains(&id.into()));
    }
}

#[test]
fn dependent_contracts_require_static_evidence() {
    let src = r#"...std::discovery::prelude.
...std::tensor::prelude.
{ adamw } = std::nn.
pub base = snapshot(graph {}).
pub pat = pattern(?x) { ?x <urn:p> ?y. }.
pub plan = compileQuery(base,pat,[<urn:a>], observe: "witnesses").
pub support = answer(execute(plan,base)).
pub member = answer(execute(compileQuery(base,pat,[<urn:a>]),base)).
pub dynamic(mode: String) = answer(execute(compileQuery(base,pat,[<urn:a>],observe: mode),base)).
pub parentEdge = edge(<urn:parent>).
pub twice = parentEdge @ parentEdge.
pub point: Float32[2] = [1,2].
pub bad: Float32[2] = [false,true].
pub picture: Float32[2] = observe("camera").
pub amount = observe("n", Int).
pub update(s) = adamw(s,point).
pub ambiguous(s,g) = adamw(s,g).
pub create(s) = adamw(s,rate: 0.1)."#;
    for (name, ty) in [
        ("support", "Int"),
        ("member", "Bool"),
        ("twice", "Relationship"),
        ("point", "DenseTensor(Float32)"),
        ("picture", "DenseTensor(Float32)"),
        ("amount", "Int"),
        ("update", "(Optimizer) -> Optimizer"),
    ] {
        query(
            src,
            &format!(r#"?hit {{ e::name "{name}"; e::signatureText "{ty}" }}."#),
            1,
        );
    }
    for name in ["bad", "dynamic", "ambiguous", "create"] {
        query(
            src,
            &format!(r#"?hit {{ e::name "{name}"; e::typeStatus e::Unknown }}."#),
            1,
        );
    }
}

#[test]
fn closed_dispatch_retains_every_possible_effect() {
    let src = r#"{ uniform } = std::random.
{ expectation, keyedScores } = std::nn.
pub scorer(params,rows) = load("weights").
pub ranked = keyedScores(scorer,1,2).
pub clean(x) = 1.
pub readData(x) = load("data").
pub choices = uniform([clean, readData]).
pub drawn = expectation(choices, f => f(0)).
pub open(d) = expectation(d, f => f(0)).
pub later(n)(x) = x + n.
pub applied = later(2)(1).
pub options = (A: Int, B: Int).
pub selected = caseOf(options,variant(options,"A",1),(A: clean,B: readData)).
pub hidden(handlers) = caseOf(options,variant(options,"A",1),handlers)."#;
    query(
        src,
        "?c { e::dispatch e::Dynamic; e::targetStatus e::Resolved; e::possibleTarget ?hit }.",
        2,
    );
    for (name, status) in [
        ("drawn", "Possible"),
        ("ranked", "Possible"),
        ("selected", "Possible"),
        ("open", "Unknown"),
        ("hidden", "Unknown"),
        ("applied", "NoKnownEffect"),
    ] {
        query(
            src,
            &format!(
                r#"?b {{ e::name "{name}"; e::declaration ?hit }}. ?hit e::effectStatus e::{status}."#
            ),
            1,
        );
    }
}

#[test]
fn checked_graph_outputs_and_tensor_dtypes() {
    let src = r#"{ tensor } = std::tensor.
pub c = (inputs: ["Int"], output: "Int", fuel: 1000).
pub known = invokeGraph(graph {}, "run", [1], c).
pub unknown = invokeGraph(graph {}, "run", [], (inputs: [], output: "List", fuel: 10)).
pub caller = invokeGraph(load("data"), "run", [1], c).
pub packed = tensor("Int64",[2,3]).
pub invalid = tensor("MadeUp",[1])."#;
    query(
        src,
        r#"?hit { e::name "known"; e::signatureText "Int" }."#,
        1,
    );
    query(
        src,
        r#"?hit { e::name "packed"; e::signatureText "DenseTensor(Int64)" }."#,
        1,
    );
    for name in ["invalid", "unknown"] {
        query(
            src,
            &format!(r#"?hit {{ e::name "{name}"; e::typeStatus e::Unknown }}."#),
            1,
        );
    }
    query(
        src,
        r#"?b { e::name "caller"; e::declaration ?hit }. ?hit e::effectStatus e::Possible."#,
        1,
    );
}
