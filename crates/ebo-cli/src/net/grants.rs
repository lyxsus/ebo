//! A host-owned list of ordered, single-use HTTP grants. The program can
//! propose a grant, but cannot supply one through the HTTP request itself.
mod cache;
mod pages;
use super::{MOST, Request, Response};
use serde::Deserialize;
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use url::Url;

pub(super) const MARKER: &str = "ebo-request-id";
const DENIED: &str = "HTTP request does not match the next host grant";
const INVALID: &str = "invalid HTTP grant";
const MISSING: &str = "missing or invalid host credential";
const UNKNOWN: &str =
    "HTTP transport failed after dispatch, outcome unknown. Do not retry automatically";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Grant {
    request_id: String,
    method: String,
    url: String,
    headers: Vec<Header>,
    body_sha256: String,
    credentials: Vec<Binding>,
    continuation: Option<pages::Continuation>,
    response_cache: Option<cache::Policy>,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Header {
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    kind: String,
    name: String,
    env: String,
}

static GRANTS: OnceLock<Mutex<VecDeque<Grant>>> = OnceLock::new();

fn token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn header(name: &str) -> bool {
    token(name)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "host"
                | "content-length"
                | "transfer-encoding"
                | "connection"
                | "proxy-connection"
                | "keep-alive"
                | "te"
                | "trailer"
                | "upgrade"
                | "proxy-authorization"
                | "authorization"
                | "cookie"
                | MARKER
        )
}

fn printable(value: &str) -> bool {
    value.bytes().all(|b| (32..=126).contains(&b))
}

fn digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Grant {
    fn validate(&self) -> Result<(), String> {
        let url = Url::parse(&self.url).map_err(|_| INVALID)?;
        // HTTP without TLS is reserved for numeric loopback fixtures.
        let local = url.host().is_some_and(|h| match h {
            url::Host::Ipv4(a) => a.is_loopback(),
            url::Host::Ipv6(a) => a.is_loopback(),
            _ => false,
        });
        if !matches!(
            self.method.as_str(),
            "GET" | "POST" | "PUT" | "PATCH" | "DELETE"
        ) || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.as_str() != self.url
            || !(url.scheme() == "https" || url.scheme() == "http" && local)
            || !digest(&self.request_id)
            || !digest(&self.body_sha256)
        {
            return Err(INVALID.into());
        }
        if let Some(p) = &self.continuation {
            if self.method != "GET"
                || self.body_sha256 != ebo_binary::digest(&[])
                || !p.valid(&self.url)
            {
                return Err(INVALID.into());
            }
        }
        if self.response_cache.as_ref().is_some_and(|p| !p.valid(self)) {
            return Err(INVALID.into());
        }
        let mut names = HashSet::new();
        for h in &self.headers {
            if !header(&h.name)
                || !printable(&h.value)
                || !names.insert(h.name.to_ascii_lowercase())
            {
                return Err(INVALID.into());
            }
        }
        let mut params: HashSet<_> = url.query_pairs().map(|(k, _)| k.into_owned()).collect();
        let mut cookies = HashSet::new();
        for b in &self.credentials {
            if !b.env.starts_with("EBO_AUTH_")
                || b.env.len() <= 9
                || !b
                    .env
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            {
                return Err(INVALID.into());
            }
            let ok = match b.kind.as_str() {
                "header" => {
                    header(&b.name)
                        && !matches!(
                            b.name.to_ascii_lowercase().as_str(),
                            "content-type" | "accept"
                        )
                        && names.insert(b.name.to_ascii_lowercase())
                }
                "query" => !b.name.is_empty() && params.insert(b.name.clone()),
                "cookie" => token(&b.name) && cookies.insert(&b.name),
                "basic" | "bearer" | "authorization" => {
                    b.name == "authorization" && names.insert(b.name.clone())
                }
                _ => false,
            };
            if !ok {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }

    fn matches(&self, req: &Request) -> bool {
        let next = self.continuation.as_ref().filter(|p| p.started());
        self.method == req.method
            && next.map_or_else(|| self.url == req.url, |p| p.matches(&self.url, &req.url))
            && self.body_sha256 == ebo_binary::digest(&req.body)
            && req.headers.len() == self.headers.len() + 1
            && req.headers.last().is_some_and(|(k, v)| {
                k == MARKER
                    && if next.is_some() {
                        digest(v)
                    } else if let Some(policy) = &self.response_cache {
                        policy.matches(&self.request_id, v)
                    } else {
                        v == &self.request_id
                    }
            })
            && self
                .headers
                .iter()
                .zip(&req.headers)
                .all(|(h, (name, value))| h.name == *name && h.value == *value)
    }

    fn dispatch(&self, target: &str, body: &[u8]) -> Result<Response, String> {
        let mut url = Url::parse(target).map_err(|_| INVALID)?;
        let mut headers = self.headers.clone();
        let mut cookies = Vec::new();
        for b in &self.credentials {
            let secret = std::env::var(&b.env).map_err(|_| MISSING)?;
            if secret.is_empty() || !printable(&secret) {
                return Err(MISSING.into());
            }
            let value = match b.kind.as_str() {
                "query" => {
                    url.query_pairs_mut().append_pair(&b.name, &secret);
                    continue;
                }
                "cookie" if !secret.contains([' ', '"', ',', ';', '\\']) => {
                    cookies.push(format!("{}={secret}", b.name));
                    continue;
                }
                "header" | "authorization" => secret,
                "basic" if secret.contains(':') => format!(
                    "Basic {}",
                    ebo_binary::Bytes::from(secret.into_bytes()).base64()
                ),
                "bearer" if !secret.contains(' ') => format!("Bearer {secret}"),
                _ => return Err(MISSING.into()),
            };
            headers.push(Header {
                name: b.name.clone(),
                value,
            });
        }
        if !cookies.is_empty() {
            headers.push(Header {
                name: "cookie".into(),
                value: cookies.join("; "),
            });
        }
        // Only a consumed grant with a resolved credential can read its cache.
        // Unmarked grants stay on the ordinary transport, including pagination.
        cache::clear();
        if let Some(policy) = &self.response_cache {
            return policy.dispatch(self, &headers, || self.exchange(url, &headers, body));
        }
        self.exchange(url, &headers, body)
    }

    fn exchange(&self, url: Url, headers: &[Header], body: &[u8]) -> Result<Response, String> {
        // A fresh agent avoids ureq's stale pooled-connection retries. Never
        // redirect a secret or repeat an authorized mutation. No URL, header
        // or library error string is included in a transport diagnostic.
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(30))
            .build();
        let mut call = agent.request(&self.method, url.as_str());
        for h in headers {
            call = call.set(&h.name, &h.value);
        }
        let answer = match if body.is_empty() {
            call.call()
        } else {
            call.send_bytes(body)
        } {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(_) => return Err(UNKNOWN.into()),
        };
        let status = answer.status();
        // A response may contain credentials in Set-Cookie or Location.
        let headers = answer
            .all("content-type")
            .into_iter()
            .map(|v| ("content-type".into(), v.to_string()))
            .collect();
        let mut body = Vec::new();
        if (200..300).contains(&status) {
            answer
                .into_reader()
                .take(MOST + 1)
                .read_to_end(&mut body)
                .map_err(|_| UNKNOWN)?;
            if body.len() as u64 > MOST {
                return Err(UNKNOWN.into());
            }
        }
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

pub fn install_grants(path: &str) -> Result<(), String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((1 << 20) + 1).read_to_end(&mut bytes))
        .map_err(|_| "cannot read HTTP grants")?;
    if bytes.len() > 1 << 20 {
        return Err("HTTP grants exceed 1 MiB".into());
    }
    let grants: VecDeque<Grant> = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    for grant in &grants {
        grant.validate()?;
    }
    GRANTS
        .set(Mutex::new(grants))
        .map_err(|_| "HTTP grants already installed")?;
    ebo_runtime::program::network::allow(send);
    ebo_runtime::program::network::allow_response_cache(cache::take);
    Ok(())
}

fn send(req: &Request) -> Result<Response, String> {
    let mut queue = GRANTS.get().ok_or(DENIED)?.lock().map_err(|_| DENIED)?;
    if !queue.front().is_some_and(|g| g.matches(req)) {
        return Err(DENIED.into());
    }
    // Consume before dispatch. Hold the lock through the response so that
    // concurrent evaluations cannot reorder a reviewed sequence.
    let mut grant = queue.pop_front().ok_or(DENIED)?;
    let result = grant.dispatch(&req.url, &req.body);
    match &result {
        Ok(r) if (200..300).contains(&r.status) => {
            if let Some(p) = &mut grant.continuation {
                if p.advance(&req.url, &r.body).is_some() {
                    queue.push_front(grant);
                }
            }
        }
        _ => queue.clear(),
    }
    result
}
