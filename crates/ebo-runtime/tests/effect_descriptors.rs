#[path = "../src/program/effect_descriptor.rs"]
mod effect_descriptor;

use effect_descriptor::{
    DescriptorError, DispatchError, ReadRequest, RecordedReceipt, ReplyEnvelope, ReplyType,
    RequestId,
};

fn request(id: &str, path: &str) -> ReadRequest {
    ReadRequest::prepare(RequestId::new(id).unwrap(), path).unwrap()
}

#[test]
fn preparation_is_inert_and_dispatch_checks_authorization_first() {
    let request = request("r-1", "data/input.txt");
    assert_eq!(request.id().as_str(), "r-1");
    assert_eq!(request.reply_type(), ReplyType::Bytes);
    let mut invoked = false;
    let denied = request.dispatch(
        |operation, path| operation == "read" && path == "data/input.txt" && false,
        |_| {
            invoked = true;
            Ok(vec![1])
        },
    );
    assert_eq!(denied, Err(DispatchError::Denied));
    assert!(!invoked);

    let reply = request
        .dispatch(
            |op, path| op == "read" && path == "data/input.txt",
            |_| {
                invoked = true;
                Ok(vec![1, 2, 3])
            },
        )
        .unwrap();
    assert!(invoked);
    assert_eq!(reply.value(), &[1, 2, 3]);
    assert_eq!(reply.id().as_str(), "r-1");
    assert_eq!(request.replay(reply.receipt()).unwrap().value(), &[1, 2, 3]);
}

#[test]
fn reply_identity_and_runtime_type_are_checked() {
    let request = request("r-1", "data/input.txt");
    assert_eq!(
        request.check_reply(ReplyEnvelope {
            id: RequestId::new("other").unwrap(),
            path: "data/input.txt".into(),
            reply_type: ReplyType::Bytes,
            bytes: vec![],
        }),
        Err(DescriptorError::WrongRequest)
    );
    assert_eq!(
        request.check_reply(ReplyEnvelope {
            id: RequestId::new("r-1").unwrap(),
            path: "data/input.txt".into(),
            reply_type: ReplyType::Json,
            bytes: vec![],
        }),
        Err(DescriptorError::WrongReplyType)
    );
    assert_eq!(
        request
            .check_reply(ReplyEnvelope {
                id: RequestId::new("r-1").unwrap(),
                path: "data/input.txt".into(),
                reply_type: ReplyType::Bytes,
                bytes: vec![8],
            })
            .unwrap()
            .into_value(),
        vec![8]
    );
}

#[test]
fn recorded_replay_returns_receipt_without_dispatch() {
    let request = request("r-1", "data/input.txt");
    let receipt = RecordedReceipt::new(
        RequestId::new("r-1").unwrap(),
        "data/input.txt",
        ReplyType::Bytes,
        vec![9],
    );
    let reply = request.replay(receipt).unwrap();
    assert_eq!(reply.into_value(), vec![9]);
    let wrong_path = RecordedReceipt::new(
        RequestId::new("r-1").unwrap(),
        "different.txt",
        ReplyType::Bytes,
        vec![9],
    );
    assert_eq!(
        request.replay(wrong_path),
        Err(DescriptorError::WrongRequest)
    );
}

#[test]
fn legacy_translation_is_explicit_and_closed() {
    let id = RequestId::new("r-legacy").unwrap();
    assert_eq!(
        ReadRequest::<Vec<u8>>::from_legacy(id.clone(), "read", "input")
            .unwrap()
            .path(),
        "input"
    );
    assert_eq!(
        ReadRequest::<Vec<u8>>::from_legacy(id, "write", "input").unwrap_err(),
        DescriptorError::UnsupportedLegacyPrimitive("write".into())
    );
}

#[test]
fn host_failure_is_preserved_for_timeout_or_cancellation_mapping() {
    let request = request("r-1", "data/input.txt");
    assert_eq!(
        request.dispatch(|_, _| true, |_| Err("cancelled".into())),
        Err(DispatchError::Failed("cancelled".into()))
    );
}
