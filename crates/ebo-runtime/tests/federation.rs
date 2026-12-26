#[path = "federation/v1.rs"]
mod v1;

use ebo_runtime::{
    lang::federation::*,
    program::{decode, encode},
};
use oxrdf::{NamedNode, Term, Variable};
use serde_json::{Value as Json, json};

const QUERY: &str = "SELECT * { SERVICE SILENT <urn:one> { ?s <urn:p> ?o } }";
const ENDPOINT: &str = "https://example.test/sparql";

fn source() -> Source {
    Source {
        dataset: NamedNode::new("urn:test").unwrap(),
        endpoint: ENDPOINT.into(),
        revision: "r1".into(),
        max_bytes: 4096,
        max_rows: 4,
        max_cells: 8,
    }
}
fn response(rows: Json) -> Reply {
    Reply {
        endpoint: ENDPOINT.into(),
        status: 200,
        media_type: "application/sparql-results+json; charset=utf-8".into(),
        revision: "r1".into(),
        coverage: Coverage::Complete,
        body: serde_json::to_vec(&json!({"head":{"vars":["o","s"]},"results":{"bindings":rows}}))
            .unwrap(),
    }
}
fn run(query: &str, source: Source, reply: Result<Reply, Error>) -> Result<Observation, Error> {
    let mut reply = Some(reply);
    let calls = Services::parse(query, None)?.authorize(|_| Some(source.clone()))?;
    Ok(calls.execute(|_, _| reply.take().unwrap())?.pop().unwrap())
}

#[test]
fn authority_is_for_the_whole_plan_and_never_implied_by_silent() {
    let plan=Services::parse("BASE <https://service.test/> PREFIX p: <urn:p:> SELECT * { VALUES ?s { <urn:private> } SERVICE <one> { ?s p:id ?o } SERVICE SILENT <two> { ?o p:name ?name } }",None).unwrap();
    assert_eq!(
        plan.requests()[0].service.as_str(),
        "https://service.test/one"
    );
    assert_eq!(
        plan.requests()[0].select,
        "SELECT * WHERE { ?s <urn:p:id> ?o . }"
    );
    assert!(
        plan.requests()
            .iter()
            .all(|r| !r.select.contains("private"))
    );
    let result = plan
        .authorize(|r| (!r.silent).then(source))
        .and_then(|a| a.execute(|_, _| panic!("unauthorized")));
    assert_eq!(result.unwrap_err(), Error::Denied);
    for endpoint in [
        "http://example.test/sparql",
        "https://user:pass@example.test/path",
        "https://example.test/path?token=bad",
        "file:///a",
        "https://example.test/#x",
    ] {
        let grant = Source {
            endpoint: endpoint.into(),
            ..source()
        };
        assert_eq!(
            run(QUERY, grant, Ok(response(json!([])))).unwrap_err(),
            Error::Denied
        );
    }
}

#[test]
fn static_only_and_resolved_syntax() {
    for (q, reason) in [
        ("SELECT * { SERVICE ?name { ?s ?p ?o } }", Error::Variable),
        (
            "SELECT * { SERVICE <urn:a> { SERVICE SILENT <urn:b> { ?s ?p ?o } } }",
            Error::Nested,
        ),
        (
            "SELECT * { SERVICE <urn:a> { ?s ?p ?o FILTER(?o=1) } }",
            Error::Unsupported,
        ),
        ("INSERT DATA { <urn:a> <urn:p> <urn:b> }", Error::Syntax),
    ] {
        assert_eq!(Services::parse(q, None).err(), Some(reason), "{q}");
    }
    for (q, silent) in [
        ("SELECT * { SERVICE <g> { ?s ?p ?o } }", false),
        (
            "SELECT * { ?s ?p ?o SERVICE <g> { ?s ?p ?o } ?s ?p ?o }",
            false,
        ),
        (
            "SELECT * { ?s ?p ?o SERVICE SILENT <g> { ?s ?p ?o } ?s ?p ?o }",
            true,
        ),
    ] {
        let plan = Services::parse(q, Some("https://service.test/base")).unwrap();
        assert_eq!(plan.requests().len(), 1);
        assert_eq!(
            plan.requests()[0].service.as_str(),
            "https://service.test/g"
        );
        assert_eq!(plan.requests()[0].silent, silent);
    }
}

#[test]
fn silent_failure_is_the_join_identity_and_empty_success_is_not() {
    let result = run(QUERY, source(), Ok(response(json!([])))).unwrap();
    assert!(result.rows.is_empty() && result.failure.is_none());
    let unavailable = Error::Service(Failure::Unavailable);
    let result = run(QUERY, source(), Err(unavailable)).unwrap();
    assert_eq!(result.rows, [vec![None, None]]);
    assert_eq!(result.failure, Some(Failure::Unavailable));
    let strict = QUERY.replace("SILENT ", "");
    assert_eq!(
        run(&strict, source(), Err(unavailable)).unwrap_err(),
        unavailable
    );
    for err in [Error::Denied, Error::Cancelled] {
        assert_eq!(run(QUERY, source(), Err(err)).unwrap_err(), err);
    }
}

#[test]
fn evidence_limits_and_malformed_data_fail_closed() {
    for (expected, reply) in [
        (
            Error::Stale,
            Reply {
                revision: "r0".into(),
                ..response(json!([]))
            },
        ),
        (
            Error::Partial,
            Reply {
                coverage: Coverage::Partial,
                ..response(json!([{}]))
            },
        ),
        (
            Error::Partial,
            Reply {
                coverage: Coverage::Unknown,
                ..response(json!([]))
            },
        ),
        (
            Error::Partial,
            Reply {
                status: 206,
                ..response(json!([]))
            },
        ),
        (
            Error::Denied,
            Reply {
                status: 403,
                ..response(json!([]))
            },
        ),
        (
            Error::Redirect,
            Reply {
                status: 302,
                ..response(json!([]))
            },
        ),
        (
            Error::Redirect,
            Reply {
                endpoint: "https://other.test/".into(),
                ..response(json!([]))
            },
        ),
        (
            Error::Malformed,
            Reply {
                media_type: "text/html".into(),
                ..response(json!([]))
            },
        ),
        (
            Error::Malformed,
            response(json!([{"z":{"type":"uri","value":"urn:extra"}}])),
        ),
        (
            Error::Malformed,
            response(json!([{"s":{"type":"uri","value":"not an IRI"}}])),
        ),
        (
            Error::Malformed,
            response(
                json!([{"o":{"type":"literal","value":"x","datatype":"urn:t","xml:lang":"en"}}]),
            ),
        ),
        (Error::RowLimit, response(json!([{}, {}, {}, {}, {}]))),
    ] {
        assert_eq!(run(QUERY, source(), Ok(reply)).unwrap_err(), expected);
    }
    for doc in [
        r#"{"head":{"vars":["s","s"]},"results":{"bindings":[]}}"#,
        r#"{"head":{"vars":["s","o"]},"results":{"bindings":[{"o":{"type":"uri","value":"urn:a"},"o":{"type":"uri","value":"urn:b"}}]}}"#,
        r#"{"head":{"vars":["s","o"]},"results":{"bindings":[]}} trailing"#,
        r#"{"head":{},"boolean":false}"#,
    ] {
        let bad = Reply {
            body: doc.as_bytes().to_vec(),
            ..response(json!([]))
        };
        assert_eq!(run(QUERY, source(), Ok(bad)).unwrap_err(), Error::Malformed);
    }
    let bytes = response(json!([{}])).body.len();
    for (max_bytes, max_cells, err) in [
        (bytes, 2, None),
        (bytes - 1, 2, Some(Error::ByteLimit)),
        (bytes, 1, Some(Error::CellLimit)),
    ] {
        assert_eq!(
            run(
                QUERY,
                Source {
                    max_bytes,
                    max_cells,
                    ..source()
                },
                Ok(response(json!([{}])))
            )
            .err(),
            err
        );
    }
}

#[test]
fn repeated_blank_labels_are_local_to_a_single_document() {
    let blank = json!({"type":"bnode","value":"b"});
    let rows = json!([{"s":blank,"o":blank},{"s":blank}, {"s":{"type":"bnode","value":"c"}}]);
    let first = run(QUERY, source(), Ok(response(rows.clone()))).unwrap();
    let second = run(QUERY, source(), Ok(response(rows))).unwrap();
    assert!(matches!(first.rows[0][0], Some(Term::BlankNode(_))));
    assert_eq!(first.rows[0][0], first.rows[0][1]);
    assert_eq!(first.rows[0][0], first.rows[1][0]);
    assert_ne!(first.rows[0][0], first.rows[2][0]);
    assert_ne!(first.rows[0][0], second.rows[0][0]);
    assert_eq!(first.values_clause().unwrap_err(), Error::ScopedBlank);
}

#[test]
fn lowering_keeps_the_algebra_duplicates_and_unbound_cells() {
    let local = json!(["Bgp", [[["V", "s"], ["I", "urn:p"], ["V", "who"]]]]);
    let service = json!([
        "Service",
        ["I", "urn:one"],
        ["Bgp", [[["V", "s"], ["I", "urn:p"], ["V", "o"]]]],
        true
    ]);
    let tree = json!(["LeftJoin", local, service, []]);
    let r = json!({"s":{"type":"uri","value":"urn:x"},"o":{"type":"literal","value":"007","datatype":"urn:code"}});
    let reply = response(json!([r,r,{"o":{"type":"literal","value":"café","xml:lang":"FR"}}]));
    let (lowered, obs) = resolve(
        decode(tree).unwrap(),
        |_| Some(source()),
        |_, _| {
            Ok(Reply {
                body: reply.body.clone(),
                ..response(json!([]))
            })
        },
    )
    .unwrap();
    let row = json!([["I", "urn:x"], ["D", "007", ["I", "urn:code"]]]);
    assert_eq!(
        encode(lowered).unwrap(),
        json!([
            "LeftJoin",
            local,
            [
                "Values",
                [["V", "s"], ["V", "o"]],
                [row, row, [[], ["L", "café", "@fr"]]]
            ],
            []
        ])
    );
    assert_eq!(
        obs[0]
            .distinct(&[Variable::new("o").unwrap()])
            .unwrap()
            .len(),
        2
    );
    assert_eq!(obs[0].rows.len(), 3);
}

#[test]
fn silent_checks_status_and_mapping_limits_on_both_host_paths() {
    for (code, reason) in [
        (403, Error::Denied),
        (302, Error::Redirect),
        (206, Error::Partial),
    ] {
        let failed = Err(Error::Service(Failure::Http(code)));
        let returned = Ok(Reply {
            status: code,
            ..response(json!([]))
        });
        for reply in [failed, returned] {
            assert_eq!(run(QUERY, source(), reply).unwrap_err(), reason);
        }
    }
    for (max_rows, max_cells, reason) in [(0, 2, Error::RowLimit), (1, 1, Error::CellLimit)] {
        let src = Source {
            max_rows,
            max_cells,
            ..source()
        };
        assert_eq!(
            run(QUERY, src, Err(Error::Service(Failure::Unavailable))).unwrap_err(),
            reason
        );
    }
}

#[test]
fn a_cancelled_read_stops_federation_even_at_a_silent_leaf() {
    use ebo_runtime::memory::{Cancelled, read_scope};
    let query = "SELECT * { SERVICE SILENT <urn:one> { ?s <urn:p> ?o }
                            SERVICE <urn:two> { ?s <urn:q> ?o } }";
    for cancel_at in 0..=2 {
        let calls = Services::parse(query, None)
            .unwrap()
            .authorize(|_| Some(source()))
            .unwrap();
        let (scope, signal) = read_scope();
        let mut sent = 0;
        let result = scope.run(|| {
            if cancel_at == 0 {
                assert!(signal.cancel());
            }
            let reply = calls.execute(|_, _| {
                sent += 1;
                if sent == cancel_at {
                    assert!(signal.cancel());
                    return Err(Error::Service(Failure::Unavailable));
                }
                Ok(response(json!([])))
            });
            assert_eq!(reply.unwrap_err(), Error::Cancelled);
        });
        assert_eq!(sent, cancel_at);
        assert_eq!(result, Err(Cancelled::Host));
        assert!(!signal.cancel());
        let (next, _) = read_scope();
        next.run(|| {
            assert_eq!(
                run(QUERY, source(), Ok(response(json!([{}]))))
                    .unwrap()
                    .rows,
                vec![vec![None, None]]
            );
        })
        .unwrap();
    }
}

#[test]
fn exact_numeric_terms_survive_both_typed_and_inline_bindings() {
    let tree = json!([
        "Service",
        ["I", "urn:one"],
        ["Bgp", [[["V", "s"], ["I", "urn:p"], ["V", "o"]]]],
        false
    ]);
    let cases = [
        ("integer", "007"),
        ("integer", "7"),
        ("integer", "9007199254740992"),
        ("integer", "9007199254740993"),
        ("decimal", "1.0000000001"),
        ("decimal", "1.0000000002"),
        ("decimal", "7"),
    ];
    let mut bindings = Vec::new();
    let mut expected = Vec::new();
    for (kind, lexical) in cases {
        let datatype = format!("http://www.w3.org/2001/XMLSchema#{kind}");
        bindings.push(json!({"o":{"type":"literal","value":lexical,"datatype":datatype}}));
        expected.push(json!([[], ["D", lexical, ["I", datatype]]]));
    }
    let (values, results) = resolve(
        decode(tree).unwrap(),
        |_| Some(source_with_room()),
        |_, _| Ok(response(json!(bindings))),
    )
    .unwrap();
    assert_eq!(
        encode(values).unwrap(),
        json!(["Values", [["V", "s"], ["V", "o"]], expected])
    );
    let result = &results[0];
    assert_eq!(
        result
            .distinct(&[Variable::new("o").unwrap()])
            .unwrap()
            .len(),
        cases.len()
    );
    for (row, (kind, lexical)) in result.rows.iter().zip(cases) {
        assert!(row[0].is_none());
        let Some(Term::Literal(lit)) = &row[1] else {
            panic!("literal expected")
        };
        assert_eq!(lit.value(), lexical);
        assert_eq!(
            lit.datatype().as_str(),
            format!("http://www.w3.org/2001/XMLSchema#{kind}")
        );
    }

    fn source_with_room() -> Source {
        Source {
            max_rows: 7,
            max_cells: 14,
            ..source()
        }
    }
}

#[test]
fn plan_preflight_runs_once_after_all_descriptors_before_any_send() {
    let leaf = |iri: &str| {
        json!([
            "Service",
            ["I", iri],
            ["Bgp", [[["V", "s"], ["I", "urn:p"], ["V", "o"]]]],
            true
        ])
    };
    let tree = || decode(json!(["Join", leaf("urn:left"), leaf("urn:right")])).unwrap();
    let denied = resolve_with_preflight(
        tree(),
        |r| (r.service.as_str() == "urn:left").then(source),
        |_| panic!("incomplete descriptors"),
        |_, _| panic!("unapproved dispatch"),
    );
    assert_eq!(denied.err(), Some(Error::Denied));
    let blocked = resolve_with_preflight(
        tree(),
        |_| Some(source()),
        |calls| {
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[0].0.service.as_str(), "urn:left");
            assert_eq!(calls[1].0.service.as_str(), "urn:right");
            Err(Error::Denied)
        },
        |_, _| panic!("SILENT bypassed preflight"),
    );
    assert_eq!(blocked.err(), Some(Error::Denied));
    let (scope, signal) = ebo_runtime::memory::read_scope();
    let stopped = scope.run(|| {
        let result = resolve_with_preflight(
            tree(),
            |_| Some(source()),
            |_| {
                assert!(signal.cancel());
                Ok(())
            },
            |_, _| panic!("cancelled dispatch"),
        );
        assert_eq!(result.err(), Some(Error::Cancelled));
    });
    assert_eq!(stopped, Err(ebo_runtime::memory::Cancelled::Host));
    let local = decode(json!(["Bgp", []])).unwrap();
    assert!(
        resolve_with_preflight(
            local,
            |_| panic!(),
            |_| panic!("no remote work"),
            |_, _| panic!()
        )
        .is_ok()
    );
}

fn independent_pair() -> ebo_runtime::program::Value {
    let leaf = |iri: &str| {
        json!([
            "Service",
            ["I", iri],
            ["Bgp", [[["V", "s"], ["I", "urn:p"], ["V", "o"]]]],
            true
        ])
    };
    decode(json!(["Join", leaf("urn:left"), leaf("urn:right")])).unwrap()
}

#[test]
fn pair_requires_both_permits_before_start_and_rechecks_before_release() {
    for deny in 0..=5 {
        let mut checks = 0;
        let mut starts = 0;
        let mut finishes = 0;
        let result = resolve_pair(
            independent_pair(),
            |_| Some(source()),
            |calls| {
                if deny == 0 {
                    Err(Error::Denied)
                } else {
                    Ok(calls.clone())
                }
            },
            || {
                checks += 1;
                if checks == deny {
                    Err(Error::Denied)
                } else {
                    Ok(())
                }
            },
            |slot, r, s, permit| {
                assert_eq!(slot, starts);
                assert_eq!(permit, (r.clone(), s.clone()));
                starts += 1;
                Ok(slot)
            },
            |slot, _, _, pending| {
                assert_eq!(slot, pending);
                finishes += 1;
                Ok(response(json!([])))
            },
        );
        assert_eq!(result.err(), Some(Error::Denied));
        assert_eq!(
            (starts, finishes),
            [(0, 0), (0, 0), (1, 0), (2, 0), (2, 1), (2, 2)][deny]
        );
    }
    let local = decode(json!(["Bgp", []])).unwrap();
    assert_eq!(
        resolve_pair::<(), ()>(
            local,
            |_| panic!(),
            |_| panic!(),
            || panic!(),
            |_, _, _, _| panic!(),
            |_, _, _, _| panic!()
        )
        .err(),
        Some(Error::Unsupported)
    );
}

#[test]
fn pair_orders_replies_and_preserves_silent_and_evidence_errors() {
    for fault in [
        None,
        Some(Error::Partial),
        Some(Error::Stale),
        Some(Error::ByteLimit),
    ] {
        let starts = std::cell::Cell::new(0);
        let result = resolve_pair(
            independent_pair(),
            |_| Some(source()),
            |_| Ok([0, 1]),
            || Ok(()),
            |i, _, _, ticket| {
                assert_eq!(i, ticket);
                starts.set(starts.get() + 1);
                Ok(i)
            },
            |i, _, _, handle| {
                assert_eq!(starts.get(), 2);
                assert_eq!(i, handle);
                if i == 0 {
                    return Err(Error::Service(Failure::Unavailable));
                }
                let mut reply = response(json!([{}, {}]));
                match fault {
                    Some(Error::Partial) => reply.coverage = Coverage::Partial,
                    Some(Error::Stale) => reply.revision.clear(),
                    Some(Error::ByteLimit) => reply.body.resize(4097, 0),
                    _ => (),
                }
                Ok(reply)
            },
        );
        if let Some(error) = fault {
            assert_eq!(result.err(), Some(error))
        } else {
            let (_, obs) = result.unwrap();
            assert_eq!(obs[0].failure, Some(Failure::Unavailable));
            assert_eq!(obs[1].rows.len(), 2);
        }
    }
    let result = resolve_pair(
        independent_pair(),
        |_| Some(source()),
        |_| Ok([(), ()]),
        || Ok(()),
        |i, _, _, _| Ok(i),
        |_, _, _, i| {
            assert_eq!(i, 0);
            Err(Error::Malformed)
        },
    );
    assert_eq!(result.err(), Some(Error::Malformed));
}

#[test]
fn cancelled_pair_drops_pending_reads_without_releasing_buffered_results() {
    use std::cell::Cell;
    struct Pending<'a>(&'a Cell<usize>);
    impl Drop for Pending<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }
    for cancel_at in 1..=3 {
        let (scope, signal) = ebo_runtime::memory::read_scope();
        let dropped = Cell::new(0);
        let outcome = scope.run(|| {
            let result = resolve_pair(
                independent_pair(),
                |_| Some(source()),
                |_| Ok([(), ()]),
                || Ok(()),
                |i, _, _, _| {
                    assert!(i < cancel_at);
                    if i + 1 == cancel_at {
                        assert!(signal.cancel());
                    }
                    Ok((Pending(&dropped), response(json!([{}]))))
                },
                |i, _, _, (_, reply)| {
                    assert_eq!((i, cancel_at), (0, 3));
                    assert!(signal.cancel());
                    Ok(reply)
                },
            );
            assert_eq!(result.err(), Some(Error::Cancelled));
        });
        assert_eq!(outcome, Err(ebo_runtime::memory::Cancelled::Host));
        assert_eq!(dropped.get(), cancel_at.min(2));
    }
}
