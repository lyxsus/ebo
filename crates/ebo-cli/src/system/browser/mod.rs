//! A Browser grant selects an engine and an exact set of pinned documents.
//! Each page gets a fresh context. Only the browser process is reused.
mod pipe;

use super::{Result, Value, decode, encode, field, http, record, text, word};
use ebo_binary::Bytes;
use pipe::Pipe;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use url::Url;

type BrowserResult<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Engine {
    Blood,
    Chromium,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    engine: Engine,
    documents: Vec<Document>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    url: String,
    file: Option<PathBuf>,
    #[serde(default)]
    get: bool,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Session {
    engine: Engine,
    viewport: Viewport,
    timeout_ms: u64,
    pages: Vec<Page>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Viewport {
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    url: String,
    actions: Vec<Json>,
}

const OPERATIONS: &[&str] = &[
    "query",
    "text",
    "html",
    "attribute",
    "wait",
    "click",
    "fill",
    "screenshot",
    "element",
];

fn validate(a: &Json) -> BrowserResult<()> {
    let op = a["op"].as_str().ok_or("Malformed")?;
    if !OPERATIONS.contains(&op) {
        return Err("Unsupported");
    }
    let valid = |k: &str, min, max| {
        a[k].as_str()
            .is_some_and(|s| (min..=max).contains(&s.len()) && !s.contains('\0'))
    };
    let n = a.as_object().ok_or("Malformed")?.len();
    let shape = match op {
        "screenshot" => n == 1,
        "attribute" => n == 3 && valid("name", 1, 256),
        "fill" => n == 3 && valid("value", 0, 16384),
        "wait" => n == 3 && matches!(a["timeoutMs"].as_u64(), Some(1..=10000)),
        _ => n == 2,
    };
    if !shape || (op != "screenshot" && !valid("selector", 1, 1024)) {
        return Err("Malformed");
    }
    Ok(())
}

fn regular(path: &Path, max: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let metadata = path
        .symlink_metadata()
        .map_err(|_| "missing browser resource")?;
    if !metadata.is_file() || metadata.len() > max {
        return Err("invalid browser resource".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(max + 1).read_to_end(&mut bytes))
        .map_err(|_| "unreadable browser resource")?;
    if bytes.len() as u64 > max {
        return Err("browser resource limit".into());
    }
    Ok(bytes)
}

impl Document {
    fn load(&self, policy: &Path, deadline: Instant) -> BrowserResult<String> {
        const MAX: u64 = 1 << 20;
        let bytes = if let Some(file) = &self.file {
            let path = policy.with_file_name(file);
            regular(&path, MAX).map_err(|_| "DocumentUnavailable")?
        } else {
            // The existing host GET has no cookie jar or redirect following.
            // The engine itself stays offline, including during interaction.
            let left = deadline
                .saturating_duration_since(Instant::now())
                .as_millis();
            if left == 0 {
                return Err("Timeout");
            }
            let response = http(&record([
                ("url", text(self.url.clone())),
                ("post", Value::Null),
                ("milliseconds", Value::Integer(left as i64)),
                ("limit", Value::Integer(MAX as i64)),
            ]))
            .map_err(|_| "FetchFailed")?;
            let part = |key| field(&response, key).map_err(|_| "FetchFailed");
            if !matches!(part("status")?, Value::Integer(200))
                || !matches!(part("whole")?, Value::Bool(true))
                || word(part("effectiveUrl")?).ok() != Some(self.url.as_str())
            {
                return Err("FetchFailed");
            }
            word(part("text")?)
                .map_err(|_| "FetchFailed")?
                .as_bytes()
                .to_vec()
        };
        if ebo_binary::digest(&bytes) != self.sha256 {
            return Err("DigestMismatch");
        }
        Ok(Bytes::from(bytes).base64())
    }
}

pub fn run(value: &Value) -> Result<Value> {
    let path = Path::new(word(field(value, "target")?)?);
    let grant: Grant =
        serde_json::from_slice(&regular(path, 65536)?).map_err(|_| "invalid browser grant")?;
    let plan: Session = serde_json::from_value(encode(field(value, "session")?.clone())?)
        .map_err(|_| "invalid browser session")?;
    let size = &plan.viewport;
    if grant.engine != plan.engine {
        return Err("browser engine mismatch".into());
    }
    if !(1..=16).contains(&plan.pages.len())
        || !(1..=30000).contains(&plan.timeout_ms)
        || !(1..=2048).contains(&size.width)
        || !(1..=2048).contains(&size.height)
        || plan.pages.iter().map(|p| p.actions.len()).sum::<usize>() > 128
    {
        return Err("browser session limit".into());
    }

    // Check every navigation before allowing any read or interaction.
    let mut permits = std::collections::BTreeMap::new();
    let mut origin = None;
    for page in &plan.pages {
        if permits.contains_key(&page.url) {
            continue;
        }
        let mut matches = grant.documents.iter().filter(|d| d.url == page.url);
        let doc = matches.next().ok_or("browser URL not granted")?;
        let url = Url::parse(&doc.url).map_err(|_| "invalid browser URL")?;
        let site = url.origin().ascii_serialization();
        let local = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if doc.file.is_some() == doc.get
            || doc.get && url.scheme() != "https" && !local
            || doc.sha256.len() != 64
            || !doc
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err("expected a pinned file or an explicit HTTPS or loopback GET".into());
        }
        if matches.next().is_some()
            || !matches!(url.scheme(), "http" | "https")
            || url.as_str() != doc.url
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query() == Some("")
            || origin.get_or_insert(site.clone()) != &site
        {
            return Err("expected unique canonical browser URLs on one origin".into());
        }
        permits.insert(page.url.clone(), doc);
    }

    let mut version = String::new();
    let mut pages = Vec::new();
    let mut position = None;
    let mut remaining: usize = 8 << 20;
    let mut run = || -> BrowserResult<()> {
        for (i, page) in plan.pages.iter().enumerate() {
            for (j, a) in page.actions.iter().enumerate() {
                position = Some((i, j));
                validate(a)?;
            }
        }
        position = None;
        let deadline = Instant::now() + Duration::from_millis(plan.timeout_ms);
        let mut browser = Pipe::open(plan.engine, origin.as_deref().unwrap(), deadline)?;
        version = browser.identify(plan.engine)?;
        let mut sources = std::collections::BTreeMap::new();
        for page in &plan.pages {
            if let std::collections::btree_map::Entry::Vacant(slot) = sources.entry(&page.url) {
                slot.insert(permits[&page.url].load(path, deadline)?);
            }
        }
        for (i, page) in plan.pages.iter().enumerate() {
            let sha = &permits[&page.url].sha256;
            let body = &sources[&page.url];
            let context = browser.open_page(size, &page.url, body)?;
            let mut values = Vec::new();
            for (j, a) in page.actions.iter().enumerate() {
                position = Some((i, j));
                let output = browser.action(a, size)?;
                remaining = remaining
                    .checked_sub(output.to_string().len())
                    .ok_or("Limit")?;
                values.push(output);
            }
            position = None;
            if browser.evaluate("location.href")? != page.url {
                return Err("NavigationDenied");
            }
            browser.session = None;
            browser.call(
                "Target.disposeBrowserContext",
                json!({"browserContextId":context}),
            )?;
            pages.push(json!({"url":page.url, "sha256":sha, "values":values}));
        }
        browser.close()
    };
    let error = run().err().unwrap_or("");
    decode(json!({
        "ok":error.is_empty(), "error":error, "at":position,
        "engine":plan.engine, "version":version, "capabilities":if version.is_empty() { &[][..] } else { OPERATIONS }, "pages":pages
    }))
}

impl Pipe {
    fn identify(&mut self, engine: Engine) -> BrowserResult<String> {
        let v = self.call("Browser.getVersion", json!({}))?;
        let revision = v["revision"].as_str().ok_or("VersionMismatch")?;
        let product = v["product"].as_str().ok_or("VersionMismatch")?;
        match engine {
            Engine::Blood if revision == "blood-browser 0.1.13" => Ok("0.1.13".into()),
            Engine::Chromium if revision.starts_with('@') => product
                .split_once('/')
                .filter(|(name, version)| {
                    matches!(*name, "Chrome" | "HeadlessChrome" | "Chromium") && !version.is_empty()
                })
                .map(|(_, version)| version.to_owned())
                .ok_or("VersionMismatch"),
            _ => Err("VersionMismatch"),
        }
    }

    fn open_page(&mut self, size: &Viewport, url: &str, body: &str) -> BrowserResult<String> {
        let context = self.call(
            "Target.createBrowserContext",
            json!({"disposeOnDetach":true}),
        )?["browserContextId"]
            .as_str()
            .ok_or("Protocol")?
            .to_owned();
        let page = self.call(
            "Target.createTarget",
            json!({"url":"about:blank","browserContextId":context}),
        )?;
        let tab = self.call(
            "Target.attachToTarget",
            json!({"targetId":page["targetId"],"flatten":true}),
        )?;
        self.session = Some(tab["sessionId"].as_str().ok_or("Protocol")?.into());
        self.call("Page.enable", json!({}))?;
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width":size.width, "height":size.height, "deviceScaleFactor":1, "mobile":false
            }),
        )?;
        self.call("Network.enable", json!({}))?;
        self.call(
            "Network.emulateNetworkConditions",
            json!({
                "offline":true,"latency":0,"downloadThroughput":-1,"uploadThroughput":-1
            }),
        )?;
        self.call("Fetch.enable", json!({"patterns":[{"urlPattern":"*"}]}))?;
        self.loaded = false;
        self.navigated = false;
        self.document = Some((url.to_owned(), body.to_owned()));
        let navigation = self.call("Page.navigate", json!({"url":url}))?;
        if navigation.get("errorText").is_some() {
            return Err("NavigationFailed");
        }
        while !self.loaded {
            self.receive()?;
        }
        if self.document.is_some() || self.evaluate("location.href")? != url {
            return Err("NavigationDenied");
        }
        Ok(context)
    }

    fn evaluate(&mut self, expression: &str) -> BrowserResult<Json> {
        let mut v = self.call(
            "Runtime.evaluate",
            json!({"expression":expression,"returnByValue":true}),
        )?;
        if v.get("exceptionDetails").is_some() || v["result"].get("value").is_none() {
            return Err("EvaluationFailed");
        }
        Ok(v["result"]["value"].take())
    }

    fn action(&mut self, a: &Json, size: &Viewport) -> BrowserResult<Json> {
        if a["op"] == "screenshot" {
            return self.capture(None, size);
        }
        let expression = format!("{}({a})", include_str!("dom.js"));
        let end = self.deadline;
        if let Some(ms) = a["timeoutMs"].as_u64() {
            self.deadline = end.min(Instant::now() + Duration::from_millis(ms));
        }
        loop {
            let mut result = self.evaluate(&expression)?;
            if let Some(error) = result["error"].as_str() {
                return Err(match error {
                    "InvalidSelector" => "InvalidSelector",
                    "NoMatch" => "NoMatch",
                    "Ambiguous" => "Ambiguous",
                    "Unsupported" => "Unsupported",
                    "Limit" => "Limit",
                    _ => "Rejected",
                });
            }
            let value = result.get_mut("value").ok_or("EvaluationFailed")?.take();
            if a["op"] == "element" {
                return self.capture(Some(value), size);
            }
            if a["op"] != "wait" || value == true {
                self.deadline = end;
                return Ok(value);
            }
            std::thread::sleep(self.left()?.min(Duration::from_millis(10)));
        }
    }

    fn capture(&mut self, clip: Option<Json>, size: &Viewport) -> BrowserResult<Json> {
        let mut params = json!({"format":"png","captureBeyondViewport":false});
        let (w, h) = (size.width as u64, size.height as u64);
        let expected = if let Some(rect) = clip {
            let dim = |k: &str| rect[k].as_u64().ok_or("OutsideViewport");
            let (x, y, width, height) = (dim("x")?, dim("y")?, dim("width")?, dim("height")?);
            if width == 0
                || height == 0
                || x.saturating_add(width) > w
                || y.saturating_add(height) > h
                || rect["scale"] != 1
            {
                return Err("OutsideViewport");
            }
            params["clip"] = rect;
            (width, height)
        } else {
            (w, h)
        };
        let shot = self.call("Page.captureScreenshot", params)?;
        let encoded = shot["data"].as_str().ok_or("InvalidImage")?;
        let bytes = Bytes::from_base64(encoded).map_err(|_| "InvalidImage")?;
        let png = bytes.as_slice();
        if !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || png.len() < 33
            || !png.ends_with(b"IEND\xaeB`\x82")
        {
            return Err("InvalidImage");
        }
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
        if (width as u64, height as u64) != expected {
            return Err("InvalidImage");
        }
        Ok(json!({"width":width,"height":height,"base64":encoded,"sha256":bytes.sha256()}))
    }
}
