use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    distributed::{Deployment, Dispatch, Event, Grant, Options, Site},
    program::{Engine, Value},
    view::View,
};
use serde_json::json;
use std::rc::Rc;

fn fixture() -> (Rc<Deployment>, Rc<View>, Grant) {
    let source = r#":: = <urn:k:>.
          ctx=snapshot(graph {a {p b; q c; t d}.}).
          all=pattern(?x){?x {p b; q c; t d}.}.
          compiled=compileQuery(ctx,all,[a],rounds:1).
          plan=place(compiled,[[one,3,2,2,1],[two,6,2,2,1],[three,5,2,2,1]],replicas:2,failures:1)."#;
    let program = Program::link(Source::new("test.rdfx", source), |_, _| panic!()).unwrap();
    let mut read = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&program, &mut read);
    let Value::Deployment(plan) = engine.select("plan").unwrap() else {
        panic!()
    };
    let Value::Snapshot(view) = engine.select("ctx").unwrap() else {
        panic!()
    };
    let grant = Grant {
        grants: plan
            .sites()
            .iter()
            .map(|s| (s.name.clone(), s.allowed))
            .collect(),
        ..Grant::default()
    };
    (plan, view, grant)
}

#[test]
fn every_world_outage_order_and_partial_batch_roundtrips() {
    let (p, v, g) = fixture();
    for world in 0..8 {
        let src = p.query().counterfactual(&v, world).unwrap();
        let expected = p.query().reference(&src).unwrap();
        for down in 0..4 {
            let mut grant = g.clone();
            if down < 3 {
                grant.offline.push(p.sites()[down].name.clone());
            }
            for reverse in [false, true] {
                let mut job = p.start(&src, &grant).unwrap();
                let Dispatch::Send(mut reqs) = job.dispatch().unwrap() else {
                    panic!()
                };
                assert_eq!(reqs.len(), 2);
                if reverse {
                    reqs.reverse();
                }
                for req in reqs {
                    let fragment = job.shard(req.site).unwrap().respond(&req).unwrap();
                    let event = Event::Received { reply: fragment };
                    assert!(job.record(event.clone()).unwrap());
                    assert!(!job.record(event).unwrap());
                    let checkpoint = job.checkpoint().clone();
                    job = p.resume(&src, &grant, &checkpoint).unwrap();
                    assert_eq!(checkpoint, *job.checkpoint());
                    let _ = job.dispatch().unwrap();
                }
                let Dispatch::Done(report) = job.dispatch().unwrap() else {
                    panic!()
                };
                assert_eq!(report["answer"], json!(expected));
                assert_eq!(job.cost(), 7);
            }
        }
    }
}

#[test]
fn denied_shards_stale_epochs_overwide_and_tampered_receipts_cannot_advance() {
    let (p, v, g) = fixture();
    let mut job = p.start(&v, &g).unwrap();
    let mut denied = g.clone();
    denied.grants.clear();
    assert!(p.start(&v, &denied).is_err());
    assert!(job.shard(0).is_err());
    let Dispatch::Send(reqs) = job.dispatch().unwrap() else {
        panic!()
    };
    let first = &reqs[0];
    let shard = job.shard(first.site).unwrap();
    let mut overwide = first.clone();
    overwide.mask = 7;
    assert!(shard.respond(&overwide).is_err());
    let reply = shard.respond(first).unwrap();
    for i in 0..6 {
        let mut bad = reply.clone();
        match i {
            0 => bad.command.revision.push('x'),
            1 => bad.command.site = usize::MAX,
            2 => bad.command.round += 1,
            3 => bad.command.deployment.push('x'),
            4 => bad.command.attempt += 1,
            _ => bad.values ^= 1,
        }
        assert!(job.record(Event::Received { reply: bad }).is_err());
        assert!(job.checkpoint().events().is_empty());
    }
    job.record(Event::Received { reply }).unwrap();
    let other = p.query().counterfactual(&v, 6).unwrap();
    assert!(p.resume(&other, &g, job.checkpoint()).is_err());
    assert!(p.resume(&v, &denied, job.checkpoint()).is_err());
    let mut corrupted = json!(job.checkpoint());
    corrupted["events"][0]["reply"]["values"] = json!(255);
    let prior = serde_json::from_value(corrupted).unwrap();
    assert!(p.resume(&v, &g, &prior).is_err());
}

#[test]
fn failures_retry_only_missing_pieces_and_cannot_invent_a_fallback() {
    let (p, v, mut g) = fixture();
    for allow in [true, false] {
        g.allow_reference = allow;
        let mut job = p.start(&v, &g).unwrap();
        let Dispatch::Send(mut reqs) = job.dispatch().unwrap() else {
            panic!()
        };
        let lost = reqs.pop().unwrap();
        job.record(Event::Lost {
            request: lost.clone(),
        })
        .unwrap();
        for req in reqs {
            let reply = job.shard(req.site).unwrap().respond(&req).unwrap();
            job.record(Event::Received { reply }).unwrap();
        }
        let Dispatch::Send(retry) = job.dispatch().unwrap() else {
            panic!()
        };
        assert_eq!(retry.iter().fold(0, |m, r| m | r.mask), lost.mask);
        for request in retry {
            assert_ne!(request.site, lost.site);
            assert_eq!(request.attempt, 2);
            job.record(Event::Lost { request }).unwrap();
        }
        let Dispatch::Done(r) = job.dispatch().unwrap() else {
            panic!()
        };
        assert_eq!(r["status"], if allow { "fallback" } else { "residual" });
        assert_eq!(
            r["answer"],
            allow.then_some(true).map_or(json!(null), |x| json!(x))
        );
    }
}

#[test]
fn admission_and_budget_diagnostics_are_distinct() {
    let (plan, _, _) = fixture();
    let source = r#":: = <urn:k:>.
      ctx=snapshot(graph {a p b.}).
      pat=pattern(?x){?x p b.}.
      compiled=compileQuery(ctx,pat,[a])."#;
    let program = Program::link(Source::new("test.rdfx", source), |_, _| panic!()).unwrap();
    let Value::QueryPlan(p) = Engine::new(&program, &mut |_, _| panic!())
        .select("compiled")
        .unwrap()
    else {
        panic!()
    };
    let sites: Vec<_> = plan
        .sites()
        .iter()
        .map(|s| Site {
            allowed: 1,
            capacity: 1,
            ..s.clone()
        })
        .collect();
    let mut opts = Options {
        budget: 0,
        ..Options::default()
    };
    assert!(
        Deployment::place(p.clone(), sites.clone(), opts)
            .err()
            .unwrap()
            .contains("budget")
    );
    opts.budget = 1;
    let limited = Deployment::place(p.clone(), sites.clone(), opts).unwrap();
    assert_eq!(limited.report()["optimal"], false);
    let mut absent = sites.clone();
    for site in &mut absent {
        site.allowed = 0;
    }
    assert!(
        Deployment::place(p.clone(), absent, opts)
            .err()
            .unwrap()
            .contains("no legal replica")
    );
    let mut full = sites;
    for site in &mut full {
        site.capacity = 0;
    }
    assert!(
        Deployment::place(p, full, opts)
            .err()
            .unwrap()
            .contains("capacity")
    );
}
