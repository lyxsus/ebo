//! `httpRequest`. The host that runs a program decides whether it may use the
//! network at all, and does the sending.
use super::{Value, values::Fields};

/// One request as the host sends it.
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What came back. A status such as 404 is an answer and not an error.
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub type Sender = fn(&Request) -> Result<Response, String>;

static SENDER: std::sync::OnceLock<Sender> = std::sync::OnceLock::new();

/// A single-use decision about bytes the host already received. No caller
/// can choose a server, a storage key or replacement response bytes here.
pub type CacheDecision = Box<dyn FnOnce(bool) -> &'static str>;
type Pending = fn(&str, &str) -> Option<CacheDecision>;
static PENDING: std::sync::OnceLock<Pending> = std::sync::OnceLock::new();

pub fn allow_response_cache(pending: Pending) {
    let _ = PENDING.set(pending);
}

pub(super) fn pending(id: &str, digest: &str) -> Option<CacheDecision> {
    PENDING.get()?(id, digest)
}

/// Let programs of this process make requests.
pub fn allow(sender: Sender) {
    let _ = SENDER.set(sender);
}

fn text(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.to_string()),
        v => Err(format!("expected a string, got {}", v.kind())),
    }
}

fn pair(v: &Value) -> Result<(String, String), String> {
    match v {
        Value::List(p) | Value::Tuple(p) => match p.to_vec().as_slice() {
            [name, value] => Ok((text(name)?, text(value)?)),
            _ => Err("a header is a [name, value] pair".into()),
        },
        _ => Err("a header is a [name, value] pair".into()),
    }
}

pub(super) fn request(args: &[Value]) -> Result<Value, String> {
    let [method, url, Value::List(headers), body] = args else {
        return Err("expected httpRequest(method, url, headers, body)".into());
    };
    let request = Request {
        method: text(method)?,
        url: text(url)?,
        headers: headers
            .to_vec()
            .iter()
            .map(pair)
            .collect::<Result<_, _>>()?,
        body: match body {
            Value::String(s) => s.as_bytes().to_vec(),
            Value::Bytes(b) => b.as_slice().to_vec(),
            v => return Err(format!("a body is a string or bytes, got {}", v.kind())),
        },
    };
    let send = SENDER
        .get()
        .ok_or("httpRequest needs the program to be run with `ebo run --allow-net`")?;
    let response = send(&request)?;
    let headers: Vec<_> = response
        .headers
        .into_iter()
        .map(|(name, value)| {
            Value::List(
                [Value::String(name.into()), Value::String(value.into())]
                    .into_iter()
                    .collect(),
            )
        })
        .collect();
    Ok(Value::Record(Fields::few([
        (
            "body",
            Value::Bytes(ebo_binary::Bytes::from(response.body).into()),
        ),
        ("headers", Value::List(headers.into_iter().collect())),
        ("status", Value::Integer(response.status.into())),
    ])))
}
