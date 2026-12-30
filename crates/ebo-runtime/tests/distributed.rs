use ebo_modules::{Program, Source};
use ebo_runtime::{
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
    let program = Program::link(Source::new("test.ebo", source), |_, _| panic!()).unwrap();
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
    let program = Program::link(Source::new("test.ebo", source), |_, _| panic!()).unwrap();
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

#[test]
fn observed_loss_replay_and_reordered_receipts_preserve_the_oracle() {
    use ebo_runtime::program::execution::{Detail, Execution, Kind, Phase, Snapshot, Work, WorkUnit};
    use std::time::Duration;

    let (plan, view, grant) = fixture();
    for world in 0..8 {
        let source = plan.query().counterfactual(&view, world).unwrap();
        let oracle = plan.query().reference(&source).unwrap();
        for reverse in [true, false] {
            let first = Execution::new();
            let mut job = plan.start_observed(&source, &grant, &first).unwrap();
            let Dispatch::Send(mut commands) = job.dispatch().unwrap() else { panic!() };
            if reverse {
                commands.reverse();
            }
            let pending = first.snapshot();
            assert_eq!(pending.tasks.values().filter(|t| t.phase == Phase::Waiting).count(), 2);
            job.dispatch().unwrap();
            assert_eq!(pending, first.snapshot());
            let lost = commands.pop().unwrap();
            let stale = job.shard(lost.site).unwrap().respond(&lost).unwrap();
            let loss = Event::Lost { request: lost.clone() };
            assert!(job.record(loss.clone()).unwrap());
            let prefix = first.snapshot();
            assert!(!job.record(loss).unwrap());
            assert!(job.record(Event::Received { reply: stale.clone() }).is_err());
            assert_eq!(first.snapshot(), prefix);
            let other = commands.pop().unwrap();
            let reply = job.shard(other.site).unwrap().respond(&other).unwrap();
            let mut tampered = reply.clone();
            tampered.values ^= 1;
            assert!(job.record(Event::Received { reply: tampered }).is_err());
            assert_eq!(first.snapshot(), prefix);
            job.record(Event::Received { reply }).unwrap();
            let checkpoint = job.checkpoint().clone();
            let cost = job.cost();
            drop(job);
            assert_eq!(first.snapshot().tasks[&0].phase, Phase::Cancelled);

            let journal = Execution::new();
            let mut restored = plan.resume_observed(&source, &grant, &checkpoint, &journal).unwrap();
            assert_eq!(restored.checkpoint(), &checkpoint);
            assert_eq!(restored.cost(), cost);
            let prefix = journal.snapshot();
            let failed = prefix.tasks.values().find(|t| t.phase == Phase::Lost).unwrap();
            assert_eq!(prefix.tasks.values().filter(|t| t.phase == Phase::Replayed).count(), 1);
            let Dispatch::Send(retries) = restored.dispatch().unwrap() else { panic!() };
            let waiting = journal.snapshot();
            assert!(restored.record(Event::Received { reply: stale }).is_err());
            assert_eq!(waiting, journal.snapshot());
            for task in waiting.tasks.values().filter(|t| t.phase == Phase::Waiting) {
                let Some(Detail::Shard { retry_of, site, attempt, replayed, .. }) =
                    task.detail.as_deref() else { panic!() };
                assert_eq!(retry_of, &[failed.task]);
                assert_ne!(*site, lost.site);
                assert_eq!(*attempt, 2);
                assert!(!replayed);
            }
            for req in retries.into_iter().rev() {
                let reply = restored.shard(req.site).unwrap().respond(&req).unwrap();
                let event = Event::Received { reply };
                assert!(restored.record(event.clone()).unwrap());
                assert!(!restored.record(event).unwrap());
            }
            let Dispatch::Done(result) = restored.dispatch().unwrap() else { panic!() };
            assert_eq!(result["answer"], json!(oracle));
            let batch = journal.read(0, Duration::ZERO);
            assert!(batch.closed);
            let mut projection = Snapshot::default();
            projection.apply(batch.events.iter().rev().cloned());
            projection.apply(batch.events.iter().cloned());
            assert_eq!(projection, journal.snapshot());
            assert_eq!(projection.tasks[&0].phase, Phase::Completed);
            let accepted: Vec<_> = batch.events.iter()
                .filter(|e| e.kind == Kind::ShardRequest && matches!(e.phase, Phase::Accepted | Phase::Replayed))
                .map(|e| match e.work {
                    Work::Exact { unit: WorkUnit::RoundReads, accepted, total: 3 } => accepted,
                    _ => panic!("wrong round denominator"),
                }).collect();
            assert!(accepted.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(accepted.last(), Some(&3));
            let wire = serde_json::to_string(&batch.events).unwrap();
            for secret in ["urn:k:", "deployment", "values", "mask", "command"] {
                assert!(!wire.contains(secret));
            }
        }
    }
}

#[test]
fn observed_cancel_revokes_pending_shards_and_recovery_rechecks_grants() {
    use ebo_runtime::program::execution::{Execution, Phase};

    let (plan, view, grant) = fixture();
    let journal = Execution::new();
    let mut job = plan.start_observed(&view, &grant, &journal).unwrap();
    let Dispatch::Send(requests) = job.dispatch().unwrap() else { panic!() };
    let req = &requests[0];
    let reply = job.shard(req.site).unwrap().respond(req).unwrap();
    job.cancel();
    job.cancel();
    assert!(job.shard(req.site).is_err());
    assert!(job.record(Event::Received { reply }).is_err());
    let Dispatch::Done(result) = job.dispatch().unwrap() else { panic!() };
    assert_eq!(result["status"], "cancelled");
    assert_eq!(job.cost(), 0);
    assert!(journal.snapshot().tasks.values().all(|t| t.phase == Phase::Cancelled));
    let denied = Execution::new();
    assert!(plan.resume_observed(&view, &Grant::default(), job.checkpoint(), &denied).is_err());
    assert_eq!(denied.snapshot().tasks[&0].phase, Phase::Failed);
}

#[test]
fn unavailable_routes_finish_as_fallback_or_residual_without_fake_completion() {
    use ebo_runtime::program::execution::{Execution, Phase};
    let (plan, view, mut grant) = fixture();
    for allow in [false, true] {
        grant.allow_reference = allow;
        let journal = Execution::new();
        let mut job = plan.start_observed(&view, &grant, &journal).unwrap();
        while let Dispatch::Send(requests) = job.dispatch().unwrap() {
            for request in requests {
                job.record(Event::Lost { request }).unwrap();
            }
        }
        let snapshot = journal.snapshot();
        assert_eq!(snapshot.tasks[&0].phase, if allow { Phase::Fallback } else { Phase::Residual });
        assert!(snapshot.tasks.values().skip(1).all(|task| task.phase == Phase::Lost));
        assert_eq!(job.answer().is_some(), allow);
    }
}

#[test]
fn partial_replay_keeps_pending_replies_live() {
    use ebo_runtime::program::execution::{Detail, Execution, Phase};

    let (plan, view, grant) = fixture();
    let mut job = plan.start(&view, &grant).unwrap();
    let Dispatch::Send(requests) = job.dispatch().unwrap() else { panic!() };
    let req = &requests[0];
    let reply = job.shard(req.site).unwrap().respond(req).unwrap();
    job.record(Event::Received { reply }).unwrap();
    let journal = Execution::new();
    let mut restored = plan.resume_observed(&view, &grant, job.checkpoint(), &journal).unwrap();
    let state = journal.snapshot();
    let waiting = state.tasks.values().find(|t| t.phase == Phase::Waiting).unwrap();
    assert!(matches!(waiting.detail.as_deref(), Some(Detail::Shard { replayed: false, .. })));
    let prior = state.tasks.values().find(|t| t.phase == Phase::Replayed).unwrap();
    assert!(matches!(prior.detail.as_deref(), Some(Detail::Shard { replayed: true, .. })));
    let req = &requests[1];
    let reply = restored.shard(req.site).unwrap().respond(req).unwrap();
    restored.record(Event::Received { reply }).unwrap();
    assert!(matches!(restored.dispatch().unwrap(), Dispatch::Done(_)));
    assert_eq!(journal.snapshot().tasks[&waiting.task].phase, Phase::Accepted);
    assert_eq!(restored.answer(), Some(&plan.query().reference(&view).unwrap()));
}

#[test]
fn stream_retries_keep_read_identity_and_replay_is_idempotent() {
    use ebo_runtime::program::execution::{
        Detail, Execution, Phase, RunIdentity,
        stream::{Frame, Producer, Replay, Shards},
    };
    use std::time::Duration;

    let (plan, view, grant) = fixture();
    for dropped in 0..2 {
        let id = RunIdentity {
            run: [1; 16],
            input: [2; 32],
            program: [3; 32],
            runtime: [4; 32],
        };
        let journal = Execution::pinned(id);
        let mut job = plan.start_observed(&view, &grant, &journal).unwrap();
        let mut first = true;
        while let Dispatch::Send(commands) = job.dispatch().unwrap() {
            for (index, request) in commands.into_iter().enumerate() {
                if first && index == dropped {
                    job.record(Event::Lost { request }).unwrap();
                } else {
                    let reply = job.shard(request.site).unwrap().respond(&request).unwrap();
                    job.record(Event::Received { reply }).unwrap();
                }
            }
            first = false;
        }
        assert_eq!(job.answer(), Some(&plan.query().reference(&view).unwrap()));
        let mut projector = Shards::default();
        let batch = journal.read(0, Duration::ZERO);
        let frames: Vec<_> = batch
            .events
            .iter()
            .map(|event| {
                let frame = projector.project(id, event);
                Frame::parse(&frame.line().unwrap()).unwrap()
            })
            .collect();
        let mut replay = Replay::new(id);
        for event in frames.iter().rev() {
            assert!(replay.apply(event.clone()).unwrap());
            assert!(!replay.apply(event.clone()).unwrap());
        }
        assert_eq!(replay.cursor(Producer::COORDINATOR), frames.len());
        let lost = frames.iter().find(|f| f.phase == Phase::Lost).unwrap();
        let reads = |frame: &Frame| match frame.detail.as_deref().unwrap() {
            Detail::Shard { reads, .. } => reads.clone(),
            _ => panic!("wrong task kind"),
        };
        let mut covered = Vec::new();
        for retry in replay.snapshot().filter(|f| !f.retry_of.is_empty()) {
            assert_eq!(retry.retry_of, [lost.key]);
            assert!(retry.key.attempt_id > lost.key.attempt_id);
            assert_eq!(retry.phase, Phase::Accepted);
            if reads(retry) == reads(lost) {
                assert_eq!(retry.key.task_id, lost.key.task_id);
            }
            covered.extend(reads(retry));
        }
        covered.sort_unstable();
        assert_eq!(covered, reads(lost));
    }
}

#[test]
fn observation_can_pause_without_cancelling_logical_work() {
    use ebo_runtime::program::execution::{Execution, Phase};
    let (plan, view, grant) = fixture();
    let log = Execution::new();
    let mut job = plan.start_observed(&view, &grant, &log).unwrap();
    let Dispatch::Send(commands) = job.dispatch().unwrap() else {
        panic!()
    };
    let saved = job.checkpoint().clone();
    job.pause_observation();
    assert!(
        log.snapshot()
            .tasks
            .values()
            .all(|e| e.phase == Phase::Paused)
    );
    assert_eq!(job.checkpoint(), &saved);
    assert_eq!(job.dispatch().unwrap(), Dispatch::Send(commands));
}
