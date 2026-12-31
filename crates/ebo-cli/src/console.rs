//! Line-oriented apps return a read, post or exit instruction. Only the caller
//! can configure the destination and bearer binding, never an app event.
use crate::app::{self, Result};
use serde_json::{Value, json};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::time::Duration;

struct Post<'a> {
    url: &'a str,
    binding: &'a str,
    agent: ureq::Agent,
}

impl<'a> Post<'a> {
    fn new(url: &'a str, binding: &'a str) -> Result<Self> {
        let dest = url::Url::parse(url).map_err(|_| "invalid console URL")?;
        if dest.scheme() != "https"
            || !dest.username().is_empty()
            || dest.password().is_some()
            || dest.fragment().is_some()
            || dest.as_str() != url
        {
            return Err("console POST requires a canonical HTTPS URL".into());
        }
        for name in binding.split(',') {
            if !(name.starts_with("EBO_AUTH_")
                && name.len() > 9
                && name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                || name == "OPENAI_API_KEY" && url == "https://api.openai.com/v1/responses")
            {
                return Err("invalid console credential binding".into());
            }
        }
        Ok(Self {
            url,
            binding,
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(Duration::from_secs(180))
                .build(),
        })
    }

    fn send(
        &self,
        body: &str,
        program: &ebo_modules::Program,
        stream: Option<&str>,
    ) -> Result<Value> {
        let key = self
            .binding
            .split(',')
            .find_map(|name| {
                std::env::var(name)
                    .ok()
                    .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
            })
            .ok_or_else(|| {
                format!(
                    "Set {} before sending a message.",
                    self.binding.replace(',', " or ")
                )
            })?;
        let response = match self
            .agent
            .post(self.url)
            .set("Content-Type", "application/json")
            .set("Authorization", &format!("Bearer {key}"))
            .send_string(body)
        {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(_) => return Err("HTTPS request failed or timed out".into()),
        };
        let status = response.status();
        let mut text = String::new();
        const LIMIT: u64 = 16 << 20;
        if let Some(prefix) = stream
            && status == 200
            && response
                .content_type()
                .eq_ignore_ascii_case("text/event-stream")
        {
            return events(
                program,
                response.into_reader().take(LIMIT),
                io::stdout().lock(),
                prefix,
                &key,
            );
        }
        response
            .into_reader()
            .take(LIMIT + 1)
            .read_to_string(&mut text)
            .map_err(|_| "failed to read UTF-8 response")?;
        if text.len() as u64 > LIMIT {
            return Err("response exceeds 16 MiB".into());
        }
        // Keep JSON numbers inside the wire text until std::json::parseJson.
        Ok(json!({"status":status,"body":text.replace(&key,"[redacted]")}))
    }
}

// Return the terminating event verbatim. Ebo owns the event schema and
// conversation state. Earlier events need neither history nor a fresh VM.
fn events(
    program: &ebo_modules::Program,
    input: impl Read,
    mut out: impl Write,
    prefix: &str,
    key: &str,
) -> Result<Value> {
    let mut started = false;
    let result = ebo_runtime::program::offline_calls(program, |call| -> Result<Value> {
        let mut fields = Vec::new();
        for line in io::BufReader::new(input).lines() {
            let line = line.map_err(|_| "Failed to read event stream")?;
            if !line.is_empty() {
                if let Some(data) = line.strip_prefix("data:") {
                    fields.push(data.strip_prefix(' ').unwrap_or(data).to_owned());
                }
                continue;
            }
            if fields.is_empty() {
                continue;
            }
            let data = fields.join("\n").replace(key, "[redacted]");
            fields.clear();
            let event = app::encode(
                call(
                    "event",
                    vec![app::decode(json!(data))?, app::decode(json!(started))?],
                )
                .map_err(|e| e.to_string())?,
            )?;
            if let Some(delta) = event["text"].as_str().filter(|s| !s.is_empty()) {
                let label = if started { "" } else { prefix };
                write!(out, "{}{}", clean(label), clean(delta))
                    .and_then(|_| out.flush())
                    .map_err(|e| e.to_string())?;
                started = true;
            }
            if event["done"] == true {
                return Ok(json!({"status":200,"body":data,"streamed":started}));
            }
        }
        Err("Event stream ended before completion".into())
    })
    .map_err(|e| e.to_string())?;
    if started {
        writeln!(out)
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
    }
    result
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

pub fn run(args: &[String]) -> Result<bool> {
    let (post, file, argv) = match args {
        [flag, url, binding, file, rest @ ..] if flag == "--post" => {
            (Some(Post::new(url, binding)?), file, rest)
        }
        [file, rest @ ..] if file != "--post" => (None, file, rest),
        _ => return Err(crate::USAGE.into()),
    };
    let program = app::link(file)?;
    let mut input = io::stdin().lock();
    let interactive = input.is_terminal();
    let mut op = app::call(
        &program,
        "console",
        vec![json!({"args":argv,"interactive":interactive})],
    )?;
    loop {
        let text = clean(op["text"].as_str().unwrap_or_default());
        if op["error"] == true {
            if !interactive || op["action"] == "exit" {
                return Err(text);
            }
            eprintln!("{text}");
        } else if !text.is_empty() {
            writeln!(io::stdout(), "{text}").map_err(|e| e.to_string())?;
        }
        match op["action"].as_str() {
            Some("exit") => return Ok(true),
            Some("read") => {
                if interactive {
                    eprint!("{}", clean(op["prompt"].as_str().unwrap_or_default()));
                    io::stderr().flush().map_err(|e| e.to_string())?;
                }
                let mut line = String::new();
                if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                    return Ok(true);
                }
                op = app::call(
                    &program,
                    "line",
                    vec![
                        op["state"].take(),
                        json!(line.trim_end_matches(['\r', '\n'])),
                    ],
                )?;
            }
            Some("post") => {
                let endpoint = post
                    .as_ref()
                    .ok_or("console POST requires --post URL BEARER_ENV")?;
                let reply = endpoint
                    .send(
                        op["body"].as_str().ok_or("expected a text body")?,
                        &program,
                        op["eventPrefix"].as_str(),
                    )
                    .unwrap_or_else(|e| json!({"status":0,"body":e}));
                let state = op["state"].take();
                op = match app::call(&program, "response", vec![state.clone(), reply]) {
                    Ok(next) => next,
                    Err(e) => app::call(
                        &program,
                        "response",
                        vec![
                            state,
                            json!({"status":0,"body":format!("Cannot process response: {e}")}),
                        ],
                    )?,
                };
            }
            _ => return Err("expected a read, post or exit action".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    // This peer will not send the second event until the first is visible.
    struct Peer<'a>(&'a RefCell<Vec<u8>>, &'a [u8]);

    impl Read for Peer<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert_eq!(&*self.0.borrow(), b"bot> hello");
            self.1.read(buf)
        }
    }

    struct Sink<'a>(&'a RefCell<Vec<u8>>);

    impl Write for Sink<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn flush_before_next_event_and_detect_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("events.ebo");
        std::fs::write(
            &file,
            r#"
...std::prelude.
pub event(data, started) = {
    e = std::json::parseJson(data).
    if(e::type == "response.completed", (text: "", done: true), (text: e::delta, done: false))
}.
"#,
        )
        .unwrap();
        let program = app::link(file.to_str().unwrap()).unwrap();
        let first = b": ping\r\nevent: delta\r\ndata: {\"type\":\"response.output_text.delta\",\r\ndata: \"delta\":\"hello\"}\r\n\r\n";
        let last = b"data: {\"type\":\"response.output_text.delta\",\"delta\":\" world\"}\n\ndata: {\"type\":\"response.completed\",\"temperature\":0.7}\n\n";
        let visible = RefCell::new(Vec::new());
        let input = first.as_slice().chain(Peer(&visible, last));
        let output = io::BufWriter::new(Sink(&visible));
        let reply = events(&program, input, output, "bot> ", "secret").unwrap();
        assert_eq!(&*visible.borrow(), b"bot> hello world\n");
        assert_eq!(reply["streamed"], true);
        assert_eq!(
            reply["body"],
            r#"{"type":"response.completed","temperature":0.7}"#
        );
        let mut partial = Vec::new();
        assert!(events(&program, first.as_slice(), &mut partial, "", "secret").is_err());
        assert_eq!(partial, b"hello\n");
    }
}
