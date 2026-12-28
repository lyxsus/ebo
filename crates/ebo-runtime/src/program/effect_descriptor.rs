//! Inert, typed descriptions of host operations. Preparing a descriptor has
//! no access to a host and cannot perform the described operation.

use std::marker::PhantomData;

/// Stable identity supplied by the caller and echoed by every reply.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(String);

impl RequestId {
    pub fn new(value: impl Into<String>) -> Result<Self, DescriptorError> {
        let value = value.into();
        if value.is_empty() {
            return Err(DescriptorError::EmptyIdentity);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Reply types supported by this first descriptor. The enum is carried over
/// the host boundary so a dynamically received value can be checked too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyType {
    Bytes,
    Json,
}

/// A reply whose Rust type is fixed by its request.
pub trait EffectReply: Sized + 'static {
    const TYPE: ReplyType;
    fn from_bytes(bytes: Vec<u8>) -> Self;
    fn as_bytes(&self) -> &[u8];
}

impl EffectReply for Vec<u8> {
    const TYPE: ReplyType = ReplyType::Bytes;
    fn from_bytes(bytes: Vec<u8>) -> Self {
        bytes
    }
    fn as_bytes(&self) -> &[u8] {
        self
    }
}

/// One existing read operation. It is data only until passed to an explicit
/// dispatcher. `R` fixes the reply type at the call site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRequest<R: EffectReply = Vec<u8>> {
    id: RequestId,
    path: String,
    marker: PhantomData<fn() -> R>,
}

impl<R: EffectReply> ReadRequest<R> {
    pub fn prepare(id: RequestId, path: impl Into<String>) -> Result<Self, DescriptorError> {
        let path = path.into();
        if path.is_empty() {
            return Err(DescriptorError::EmptyPath);
        }
        Ok(Self {
            id,
            path,
            marker: PhantomData,
        })
    }

    pub fn id(&self) -> &RequestId {
        &self.id
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn reply_type(&self) -> ReplyType {
        R::TYPE
    }

    /// Reuse the string descriptor accepted by the current host boundary,
    /// checking the primitive and path before translating it.
    pub fn from_legacy(id: RequestId, does: &str, value: &str) -> Result<Self, DescriptorError> {
        if does != "read" {
            return Err(DescriptorError::UnsupportedLegacyPrimitive(does.to_owned()));
        }
        Self::prepare(id, value)
    }

    /// Check both request identity and the runtime reply tag before creating
    /// the statically typed reply.
    pub fn check_reply(&self, envelope: ReplyEnvelope) -> Result<Reply<R>, DescriptorError> {
        if envelope.id != self.id {
            return Err(DescriptorError::WrongRequest);
        }
        if envelope.path != self.path {
            return Err(DescriptorError::WrongRequest);
        }
        if envelope.reply_type != R::TYPE {
            return Err(DescriptorError::WrongReplyType);
        }
        Ok(Reply {
            id: envelope.id,
            path: envelope.path,
            value: R::from_bytes(envelope.bytes),
            marker: PhantomData,
        })
    }

    /// Consume a recorded receipt after checking that it belongs to this exact
    /// request. This path never invokes the supplied operation callback.
    pub fn replay(&self, receipt: RecordedReceipt) -> Result<Reply<R>, DescriptorError> {
        self.check_reply(receipt.into_envelope())
    }

    /// Ask the existing host policy first, then invoke at most once. A denied
    /// request never reaches `invoke`. Callback errors remain unchanged, which
    /// preserves the host's timeout and cancellation failure behavior.
    pub fn dispatch(
        &self,
        authorize: impl FnOnce(&str, &str) -> bool,
        invoke: impl FnOnce(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Reply<R>, DispatchError> {
        if !authorize("read", &self.path) {
            return Err(DispatchError::Denied);
        }
        let bytes = invoke(&self.path).map_err(DispatchError::Failed)?;
        self.check_reply(ReplyEnvelope {
            id: self.id.clone(),
            path: self.path.clone(),
            reply_type: R::TYPE,
            bytes,
        })
        .map_err(DispatchError::InvalidReply)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply<R: EffectReply = Vec<u8>> {
    id: RequestId,
    path: String,
    value: R,
    marker: PhantomData<fn() -> R>,
}

impl<R: EffectReply> Reply<R> {
    pub fn id(&self) -> &RequestId {
        &self.id
    }
    pub fn value(&self) -> &R {
        &self.value
    }
    pub fn into_value(self) -> R {
        self.value
    }
    pub fn receipt(&self) -> RecordedReceipt {
        let bytes = self.value.as_bytes().to_vec();
        RecordedReceipt {
            id: self.id.clone(),
            path: self.path.clone(),
            reply_type: R::TYPE,
            bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyEnvelope {
    pub id: RequestId,
    pub path: String,
    pub reply_type: ReplyType,
    pub bytes: Vec<u8>,
}

/// A checked, replayable result. This is a value, not permission to dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedReceipt {
    id: RequestId,
    path: String,
    reply_type: ReplyType,
    bytes: Vec<u8>,
}

impl RecordedReceipt {
    pub fn new(
        id: RequestId,
        path: impl Into<String>,
        reply_type: ReplyType,
        bytes: Vec<u8>,
    ) -> Self {
        Self {
            id,
            path: path.into(),
            reply_type,
            bytes,
        }
    }
    fn into_envelope(self) -> ReplyEnvelope {
        ReplyEnvelope {
            id: self.id,
            path: self.path,
            reply_type: self.reply_type,
            bytes: self.bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DescriptorError {
    EmptyIdentity,
    EmptyPath,
    UnsupportedLegacyPrimitive(String),
    WrongRequest,
    WrongReplyType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatchError {
    Denied,
    Failed(String),
    InvalidReply(DescriptorError),
}
