use super::*;
use std::io::Cursor;

#[test]
fn reject_wrong_versions_lengths_and_injected_fields() {
    let mut bytes = Vec::new();
    send(&mut bytes, &Request::Hello).unwrap();
    assert!(matches!(
        receive::<_, Request>(Cursor::new(&bytes)),
        Ok(Request::Hello)
    ));
    let n = bytes.len();
    assert!(receive::<_, Request>(&bytes[..n - 1]).is_err());
    for length in [0, MAX_MESSAGE + 1, u32::MAX as usize] {
        assert!(receive::<_, Request>(&(length as u32).to_be_bytes()[..]).is_err());
    }
    for raw in [
        r#"{"version":"ebo/remote/9","message":{"op":"hello"}}"#,
        r#"{"version":"ebo/remote/1","message":{"op":"poll","source":"private"}}"#,
        r#"{"version":"ebo/remote/1","message":{"op":"submit","job":{}}}"#,
    ] {
        let mut bytes = (raw.len() as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(raw.as_bytes());
        assert!(receive::<_, Request>(Cursor::new(bytes)).is_err());
    }
}

#[test]
fn task_authority_has_fixed_bounds() {
    let limits = Budget {
        milliseconds: 2000,
        bytes: 64 << 20,
    };
    assert!(limits.permits(limits));
    assert!(!limits.permits(Budget {
        milliseconds: 2001,
        ..limits
    }));
    assert!(!limits.permits(Budget { bytes: 0, ..limits }));
    let id = Id {
        run: [7; 16],
        task: 1,
        attempt: 1,
    };
    assert!(id.check().is_ok());
    assert!(Id { task: 0, ..id }.check().is_err());
    assert!(
        Id {
            attempt: MAX_ATTEMPTS + 1,
            ..id
        }
        .check()
        .is_err()
    );
    let artifact = config::Artifact {
        source: "pub f(n)=n.".into(),
        target: "f".into(),
        entry: Entry::Function,
    };
    assert_ne!(
        artifact.pin(),
        config::Artifact {
            entry: Entry::Plan,
            ..artifact.clone()
        }
        .pin()
    );
    assert_ne!(
        artifact.pin(),
        config::Artifact {
            target: "g".into(),
            ..artifact.clone()
        }
        .pin()
    );
    assert_ne!(
        artifact.pin(),
        config::Artifact {
            source: "pub f(n)=1.".into(),
            ..artifact.clone()
        }
        .pin()
    );
}
#[test]
fn producer_time_is_local_even_after_network_reordering() {
    use ebo_runtime::program::execution::stream::{Alignment, Replay};
    const RUN: RunIdentity = RunIdentity {
        run: [1; 16],
        input: [2; 32],
        program: [3; 32],
        runtime: [4; 32],
    };
    let sample = |producer, sequence| {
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
    };

    let window = Alignment::bracket(10_000_000, 99_000_000).unwrap();
    assert!(Alignment::bracket(90, 10).is_none());
    let mut records = Replay::new(RUN);
    let a = Producer::worker(1, 101);
    let b = Producer::worker(2, 202);
    let mut first = sample(a, 1);
    first.elapsed_ns = 4_000_000;
    first.alignment = Some(window);
    let mut next = first.clone();
    next.sequence = 2;
    next.elapsed_ns = 17_000_000;
    next.phase = Phase::Completed;
    let mut other = sample(b, 1);
    other.elapsed_ns = 1;
    other.alignment = Alignment::bracket(100_000_000, 150_000_000);
    assert!(records.apply(next.clone()).unwrap());
    assert!(records.has_gaps());
    assert!(records.apply(other.clone()).unwrap());
    assert!(!records.apply(other).unwrap());
    assert!(records.apply(first.clone()).unwrap());
    assert!(!records.has_gaps());
    assert_eq!(records.after(a, 1).next(), Some(&next));
    assert_eq!(records.cursor(a), 2);
    assert_eq!(records.cursor(b), 1);
    first.alignment = Some(Alignment {
        lower_ns: 1,
        upper_ns: 0,
    });
    assert!(first.line().is_err());
    first.alignment = None;
    first.reason = Some(Reason::Evaluation);
    assert!(first.line().is_err());
    first.phase = Phase::Failed;
    assert!(first.line().is_ok());
    first.launch_ns = Some(10);
    assert!(first.line().is_err());
}
