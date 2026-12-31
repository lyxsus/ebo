//! Redis is a host capability for a particular granted reply. The program can
//! decline storage, but cannot supply bytes to write or address other keys.
use super::{Grant, Header, MOST, Response, digest};
use ebo_runtime::program::network::CacheDecision;
use redis::Connection;
use ring::{
    aead, hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    env,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const TIMEOUT: Duration = Duration::from_millis(250);
const STATUS: &str = "ebo-cache-status";
const PREFIX: &str = "ebo:llm:v1:";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Policy {
    kind: String,
    scope: String,
    max_bytes: usize,
}

struct Store {
    client: redis::Client,
    key: String,
    cipher: aead::LessSafeKey,
    ttl: u32,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    created: u64,
    mime: String,
    body: String,
}

struct Pending {
    id: String,
    digest: String,
    store: Store,
    entry: Entry,
}

thread_local! {
    // Bound pending storage to the most recent request on this evaluator.
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

pub(super) fn clear() {
    PENDING.set(None);
}

pub(super) fn take(id: &str, digest: &str) -> Option<CacheDecision> {
    let pending = PENDING.take()?;
    if pending.id != id || pending.digest != digest {
        return None;
    }
    Some(Box::new(move |accepted| {
        if !accepted {
            "rejected"
        } else if pending.store.write(&pending.entry).is_some() {
            "miss"
        } else {
            "unavailable"
        }
    }))
}

fn now() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn mark(mut response: Response, status: &str) -> Response {
    response.headers.push((STATUS.into(), status.into()));
    response
}

impl Policy {
    // The wire payload is intentionally identical across independent reads.
    // Require the requesting program and host grant to agree on cache policy
    // before consuming the grant. This marker never reaches the provider.
    pub(super) fn matches(&self, id: &str, marker: &str) -> bool {
        marker == format!("{id}/{}/{}/{}", self.kind, self.scope, self.max_bytes)
    }

    pub(super) fn valid(&self, grant: &Grant) -> bool {
        self.kind == "redis-v1"
            && digest(&self.scope)
            && (1..=MOST as usize).contains(&self.max_bytes)
            && grant.method == "POST"
            && grant.continuation.is_none()
            && matches!(&grant.credentials[..], [cred] if cred.kind == "bearer")
    }

    pub(super) fn dispatch(
        &self,
        grant: &Grant,
        headers: &[Header],
        send: impl FnOnce() -> Result<Response, String>,
    ) -> Result<Response, String> {
        let configured = env::var("EBO_LLM_CACHE").unwrap_or_else(|_| "on".into());
        let ttl =
            env::var("EBO_LLM_CACHE_TTL_SECONDS").map_or(86_400, |v| v.parse::<u32>().unwrap_or(0));
        if ttl == 0
            || !matches!(
                configured.to_ascii_lowercase().as_str(),
                "on" | "1" | "true"
            )
        {
            return send().map(|r| mark(r, "bypass"));
        }
        let Some(store) = Store::open(self, grant, headers, ttl) else {
            return send().map(|r| mark(r, "unavailable"));
        };
        match store.read(self.max_bytes) {
            Err(_) => return send().map(|r| mark(r, "unavailable")),
            Ok(Some(hit)) => return Ok(mark(hit, "hit")),
            Ok(None) => {}
        }
        let response = send()?;
        if response.status != 200
            || response.body.is_empty()
            || response.body.len() > self.max_bytes
        {
            return Ok(mark(response, "rejected"));
        }
        let ([(name, mime)], Ok(text), Some(created)) = (
            response.headers.as_slice(),
            std::str::from_utf8(&response.body),
            now(),
        ) else {
            return Ok(mark(response, "rejected"));
        };
        if name != "content-type" || mime.len() > 1024 {
            return Ok(mark(response, "rejected"));
        }
        PENDING.set(Some(Pending {
            id: grant.request_id.clone(),
            digest: ebo_binary::digest(&response.body),
            store,
            entry: Entry {
                created,
                mime: mime.clone(),
                body: text.into(),
            },
        }));
        Ok(mark(response, "pending"))
    }
}

impl Store {
    fn open(policy: &Policy, grant: &Grant, headers: &[Header], ttl: u32) -> Option<Self> {
        let addr =
            env::var("EBO_LLM_REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379/0".into());
        let client = redis::Client::open(addr.as_str()).ok()?;
        let secret = &headers.iter().find(|h| h.name == "authorization")?.value;
        // The bearer never leaves the host except on the requested HTTP call.
        // Bind even a reused caller ID to the exact granted bytes and route.
        let secret = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
        let public: Vec<_> = grant.headers.iter().map(|h| (&h.name, &h.value)).collect();
        let identity = serde_json::to_vec(&(
            PREFIX,
            &policy.scope,
            &grant.request_id,
            &grant.method,
            &grant.url,
            public,
            &grant.body_sha256,
            policy.max_bytes,
            ttl,
        ))
        .ok()?;
        let tag = hmac::sign(&secret, &identity);
        let key = format!("{PREFIX}{}", ebo_binary::digest(tag.as_ref()));
        let material = hmac::sign(&secret, b"ebo:llm:v1:response-encryption");
        let cipher = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::CHACHA20_POLY1305, material.as_ref()).ok()?,
        );
        Some(Self {
            client,
            key,
            cipher,
            ttl,
        })
    }

    fn connect(&self) -> redis::RedisResult<Connection> {
        let conn = self.client.get_connection_with_timeout(TIMEOUT)?;
        conn.set_read_timeout(Some(TIMEOUT))?;
        conn.set_write_timeout(Some(TIMEOUT))?;
        Ok(conn)
    }

    fn read(&self, limit: usize) -> redis::RedisResult<Option<Response>> {
        // Bound reads even if another application has overwritten a key.
        let mut bytes: Vec<u8> = redis::cmd("GETRANGE")
            .arg(&self.key)
            .arg(0)
            .arg(2 * limit + 8192)
            .query(&mut self.connect()?)?;
        Ok(self.decode(&mut bytes, limit))
    }

    fn decode(&self, bytes: &mut [u8], limit: usize) -> Option<Response> {
        let (nonce, sealed) = bytes.split_at_mut_checked(aead::NONCE_LEN)?;
        let clear = self
            .cipher
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(nonce).ok()?,
                aead::Aad::from(self.key.as_bytes()),
                sealed,
            )
            .ok()?;
        let entry: Entry = serde_json::from_slice(clear).ok()?;
        if now()?.checked_sub(entry.created)? >= self.ttl.into() || entry.body.len() > limit {
            return None;
        }
        Some(Response {
            status: 200,
            headers: vec![("content-type".into(), entry.mime)],
            body: entry.body.into_bytes(),
        })
    }

    fn write(&self, entry: &Entry) -> Option<()> {
        let mut nonce = [0u8; aead::NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut bytes = serde_json::to_vec(entry).ok()?;
        self.cipher
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(self.key.as_bytes()),
                &mut bytes,
            )
            .ok()?;
        let sealed = [nonce.as_slice(), &bytes].concat();
        redis::cmd("SET")
            .arg(&self.key)
            .arg(sealed)
            .arg("EX")
            .arg(self.ttl)
            .query::<()>(&mut self.connect().ok()?)
            .ok()
    }
}
