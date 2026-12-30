use super::*;

const RUN: RunIdentity = RunIdentity {
    run: [1; 16],
    input: [2; 32],
    program: [3; 32],
    runtime: [4; 32],
};

fn sample(producer: Producer, sequence: usize) -> Frame {
    let parent = Key::task(7, 2);
    let mut f = Frame::new(
        RUN,
        producer,
        sequence,
        parent.child(producer, 0),
        Kind::Evaluation,
        Phase::Started,
        25,
    );
    f.parent = Some(parent);
    f
}

#[test]
fn reversed_and_duplicate_delivery_preserve_contiguous_per_epoch_cursors() {
    let mut log = Replay::new(RUN);
    for worker in [
        Producer::worker(1, 1),
        Producer::worker(1, 2),
        Producer::worker(2, 1),
    ] {
        let mut done = sample(worker, 2);
        done.phase = Phase::Completed;
        assert!(log.apply(done.clone()).unwrap());
        assert_eq!(log.cursor(worker), 0);
        assert!(log.has_gaps());
        assert!(!log.apply(done.clone()).unwrap());
        let mut conflict = done.clone();
        conflict.phase = Phase::Failed;
        assert!(log.apply(conflict).is_err());
        assert!(log.apply(sample(worker, 1)).unwrap());
        assert_eq!(log.cursor(worker), 2);
        assert!(!log.has_gaps());
        assert_eq!(log.after(worker, 1).collect::<Vec<_>>(), [&done]);
    }
    assert_eq!(log.snapshot().count(), 3);
    assert!(log.snapshot().all(|e| e.phase == Phase::Completed));
}

#[test]
fn reject_foreign_runs_escaped_edges_unknown_fields_and_invalid_denominators() {
    let producer = Producer::worker(2, 9);
    let original = sample(producer, 1);
    let bytes = original.line().unwrap();
    assert_eq!(Frame::parse(&bytes).unwrap(), original);
    assert!(Frame::parse(&bytes[..bytes.len() - 1]).is_err());
    assert!(Frame::parse(&vec![b'\n'; MAX_FRAME + 1]).is_err());
    let mut json = serde_json::to_value(&original).unwrap();
    json["secret"] = "payload".into();
    assert!(Frame::parse(format!("{json}\n").as_bytes()).is_err());
    let mut json = serde_json::to_value(&original).unwrap();
    json["identity"]["payload"] = "secret".into();
    assert!(Frame::parse(format!("{json}\n").as_bytes()).is_err());
    let mut log = Replay::new(RUN);
    let mut fabricated = original.clone();
    fabricated.phase = Phase::Accepted;
    assert!(log.apply(fabricated).is_err());
    let mut bad = original.clone();
    bad.identity.input[0] ^= 1;
    assert!(log.apply(bad).is_err());
    let mut bad = original.clone();
    bad.parent = Some(Key::task(7, 1));
    assert!(log.apply(bad).is_err());
    let mut bad = original.clone();
    bad.work = Progress::Exact {
        unit: WorkUnit::MapItems,
        accepted: 3,
        total: 2,
    };
    assert!(log.apply(bad).is_err());
    let mut bad = original.clone();
    bad.producer.worker_epoch += 1;
    assert!(log.apply(bad).is_err());
    assert!(log.snapshot().next().is_none());
    assert!(log.apply(original).unwrap());
}

#[test]
fn nested_worker_edges_never_collide_with_local_task_numbers() {
    use super::super::Execution;
    let journal = Execution::pinned(RUN);
    let mut root = journal
        .task(Kind::Evaluation, None, None, vec![], Work::Unknown)
        .unwrap();
    root.start(None);
    let mut source = journal
        .task(Kind::Binding, Some(0), None, vec![], Work::Unknown)
        .unwrap();
    source.start(None);
    source.end(Phase::Completed);
    let mut reuse = journal
        .task(Kind::Binding, Some(0), None, vec![1], Work::Unknown)
        .unwrap();
    reuse.reuse(1);
    reuse.end(Phase::Reused);
    root.end(Phase::Completed);
    let worker = Producer::worker(1, 2);
    let task = Key::task(1, 2);
    let state = journal.snapshot();
    let projected = Frame::local(RUN, &state.tasks[&2], Some((worker, task)));
    assert_eq!(projected.parent, Some(task.child(worker, 0)));
    assert_eq!(projected.shared_work, Some(task.child(worker, 1)));
    assert_eq!(projected.dependencies, [task.child(worker, 1)]);
    assert_ne!(projected.shared_work, Some(task));
    assert!(projected.line().is_ok());
}

#[test]
fn bounded_replay_rejects_excess_producers_without_advancing_them() {
    let mut log = Replay::new(RUN);
    for epoch in 1..=MAX_PRODUCERS {
        log.apply(sample(Producer::worker(0, epoch as u64), 1))
            .unwrap();
    }
    let next = Producer::worker(0, (MAX_PRODUCERS + 1) as u64);
    assert!(log.apply(sample(next, 1)).is_err());
    assert_eq!(log.cursor(next), 0);
    assert_eq!(log.snapshot().count(), MAX_PRODUCERS);
}
