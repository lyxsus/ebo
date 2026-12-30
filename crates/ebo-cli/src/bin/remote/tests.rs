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
