//! Requests of programs run with `--allow-net`.
use ebo_runtime::program::network::{Request, Response};
use std::io::Read;
use std::time::Duration;

const MOST: u64 = 64 << 20;

pub fn send(request: &Request) -> Result<Response, String> {
    let url = &request.url;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!("httpRequest takes an http or https URL, got {url}"));
    }
    let failed = |e: &dyn std::fmt::Display| format!("request to {url} failed: {e}");
    let builder = ureq::AgentBuilder::new().timeout(Duration::from_secs(30));
    let mut call = builder.build().request(&request.method, url);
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
    for name in answer.headers_names() {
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
