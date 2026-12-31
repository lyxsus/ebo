//! HTTP transports selected by the host.
mod grants;
use ebo_runtime::program::network::{Request, Response};
pub use grants::install_grants;
use std::collections::HashSet;
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

const MOST: u64 = 64 << 20;

/// The host explicitly authorizes this transport for the life of the
/// process. Reuse idle connections, not requests or response state.
/// ureq is built without cookies; each request still starts with its own
/// headers and body. Its existing timeout and redirect policy are unchanged.
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(30))
            .max_idle_connections(16)
            .max_idle_connections_per_host(2)
            .build()
    })
}

pub fn send(request: &Request) -> Result<Response, String> {
    if request
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case(grants::MARKER))
    {
        return Err("this request needs --http-grants FILE".into());
    }
    let url = &request.url;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!("httpRequest takes an http or https URL, got {url}"));
    }
    let failed = |e: &dyn std::fmt::Display| format!("request to {url} failed: {e}");
    let mut call = agent().request(&request.method, url);
    for (name, value) in &request.headers {
        call = call.set(name, value);
    }
    let answer = if request.body.is_empty() {
        call.call()
    } else {
        call.send_bytes(&request.body)
    };
    let answer = match answer {
        Ok(a) | Err(ureq::Error::Status(_, a)) => a,
        Err(e) => return Err(failed(&e)),
    };
    let status = answer.status();
    let mut headers = vec![];
    let mut seen = HashSet::new();
    for name in answer.headers_names() {
        // headers_names lists each occurrence, while all(name) lists the
        // whole group. Visit each name once, retaining all values, including
        // genuinely identical repeated fields.
        if !seen.insert(name.clone()) {
            continue;
        }
        for value in answer.all(&name) {
            headers.push((name.clone(), value.to_string()));
        }
    }
    let mut body = vec![];
    answer
        .into_reader()
        .take(MOST + 1)
        .read_to_end(&mut body)
        .map_err(|e| failed(&e))?;
    if body.len() as u64 > MOST {
        return Err(failed(&"the response is larger than 64 MiB"));
    }
    Ok(Response {
        status,
        headers,
        body,
    })
}
