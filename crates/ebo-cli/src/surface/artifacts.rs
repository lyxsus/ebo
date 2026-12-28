// Local, non-executing file port. Raw bytes never enter the session event JSON.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Seek, SeekFrom},
    process::ExitCode,
    sync::{Arc, Mutex},
    thread,
};
use tiny_http::{Header, Request, Response};
pub const MAX: usize = 64 << 20;
pub struct Blob {
    pub owner: String,
    pub facts: Json,
    pub bytes: Arc<Vec<u8>>,
    pub shared: bool,
    pub received: Instant,
    pub illustration: Option<Json>,
    pub reading: Option<Json>,
}
pub type Vault = Arc<Mutex<HashMap<String, Blob>>>;
pub fn token() -> Result<String> {
    let mut buf = [0; 24];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(err)?;
    Ok(buf.iter().map(|x| format!("{x:02x}")).collect())
}
pub fn download(req: Request, vault: &Vault, id: &str) {
    let data = vault.lock().unwrap().get(id).map(|b| b.bytes.clone());
    if let Some(bytes) = data {
        let response = Response::new(
            tiny_http::StatusCode(200),
            vec![
                Header::from_bytes("Content-Type", "application/octet-stream").unwrap(),
                Header::from_bytes("Content-Disposition", "attachment").unwrap(),
                Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap(),
                Header::from_bytes("Cache-Control", "no-store").unwrap(),
            ],
            io::Cursor::new(bytes.as_ref().clone()),
            Some(bytes.len()),
            None,
        );
        let _ = req.respond(response);
    } else {
        let _ = req.respond(Response::empty(404));
    }
}
pub fn ingest(input: &mut dyn Read, name: &str, owner: String, vault: &Vault) -> Result<String> {
    let name = url::form_urlencoded::parse(format!("n={name}").as_bytes())
        .next()
        .ok_or("filename")?
        .1
        .into_owned();
    if name.is_empty()
        || name.len() > 1024
        || name.contains('/')
        || name.chars().any(char::is_control)
    {
        return Err("Invalid filename".into());
    }
    let mut bytes = Vec::new();
    input
        .take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > MAX {
        return Err("Maximum file size is 64 MiB".into());
    }
    let id = token()?;
    let mut facts =
        inspect(&bytes).unwrap_or_else(|| empty("Binary", "Decoder unavailable or timed out"));
    facts["id"] = json!(id);
    facts["name"] = json!(name);
    facts["size"] = json!(bytes.len());
    facts["digest"] = json!(format!("{:x}", Sha256::digest(&bytes)));
    let mut store = vault.lock().unwrap();
    store.retain(|_, b| b.shared || b.received.elapsed() < Duration::from_secs(3600));
    if store.len() >= 256
        || store.values().map(|b| b.bytes.len()).sum::<usize>() + bytes.len() > 256 << 20
    {
        return Err("Local file capacity reached. Discard unused drafts or restart.".into());
    }
    store.insert(
        id.clone(),
        Blob {
            owner,
            facts,
            bytes: Arc::new(bytes),
            shared: false,
            received: Instant::now(),
            illustration: None,
            reading: None,
        },
    );
    Ok(id)
}
// Decoders run outside the resident VM. Fixed command, no original paths or secrets.
fn run(mut cmd: Command, bytes: &[u8], seconds: u64) -> Option<Vec<u8>> {
    let mut source = tempfile::tempfile().ok()?;
    source.write_all(bytes).ok()?;
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut sink = tempfile::tempfile().ok()?;
    cmd.env_clear();
    if let Some(bin) = std::env::var_os("EBO_PDF_BIN") {
        cmd.env("EBO_PDF_BIN", bin);
    }
    let mut child = cmd
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(source)
        .stdout(sink.try_clone().ok()?)
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let now = Instant::now();
    loop {
        if now.elapsed() > Duration::from_secs(seconds) || sink.metadata().ok()?.len() > 4 << 20 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if let Some(status) = child.try_wait().ok()? {
            if !status.success() {
                return None;
            }
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    sink.rewind().ok()?;
    let mut data = Vec::new();
    sink.take((4 << 20) + 1).read_to_end(&mut data).ok()?;
    (data.len() <= 4 << 20).then_some(data)
}
fn inspect(bytes: &[u8]) -> Option<Json> {
    let mut cmd = Command::new(std::env::current_exe().ok()?);
    cmd.arg("--surface-decode-stdin");
    serde_json::from_slice(&run(cmd, bytes, 22)?).ok()
}
pub fn decode_stream() -> ExitCode {
    // Limits apply only to this disposable decoding process and its children.
    #[cfg(unix)]
    for (resource, max) in [
        (libc::RLIMIT_CPU, 16),
        (libc::RLIMIT_FSIZE, MAX as u64),
        (libc::RLIMIT_AS, 2048 << 20),
    ] {
        let lim = libc::rlimit {
            rlim_cur: max as _,
            rlim_max: max as _,
        };
        unsafe {
            libc::setrlimit(resource, &lim);
        }
    }
    let mut bytes = vec![];
    if io::stdin()
        .take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX
    {
        return ExitCode::FAILURE;
    }
    if serde_json::to_writer(io::stdout(), &decode(&bytes)).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
fn empty(kind: &str, note: &str) -> Json {
    json!({"kind":kind,"note":note,"columns":[],"rows":[],"text":"","clipped":false})
}
fn clip(s: &str, n: usize) -> String {
    s.chars()
        .take(n)
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))
        .collect()
}
fn text(kind: &str, s: &str, note: &str) -> Json {
    let mut v = empty(kind, note);
    v["text"] = json!(clip(s, 24000));
    v["clipped"] = json!(s.chars().nth(24000).is_some());
    v
}
fn table(kind: &str, cols: Vec<String>, rows: Vec<Vec<String>>, s: &str, partial: bool) -> Json {
    let mut v = text(kind, s, "Decoded records");
    let cut = cols.len() > 12
        || rows.len() > 100
        || rows
            .iter()
            .flatten()
            .chain(cols.iter())
            .any(|c| c.chars().nth(240).is_some());
    let trim = |r: Vec<String>| r.iter().take(12).map(|c| clip(c, 240)).collect::<Vec<_>>();
    v["columns"] = json!(trim(cols));
    v["rows"] = json!(rows.into_iter().take(100).map(trim).collect::<Vec<_>>());
    v["clipped"] = json!(partial || cut || v["clipped"] == true);
    v
}
fn content(s: &str) -> Json {
    let src = s.trim_start_matches('\u{feff}');
    if src.len() <= 4 << 20 && src.trim_start().starts_with(['[', '{']) {
        if let Ok(value) = serde_json::from_str::<Json>(src) {
            let rows = match &value {
                Json::Array(a) => a.as_slice(),
                Json::Object(m) => m
                    .values()
                    .find_map(|v| {
                        v.as_array()
                            .filter(|a| a.first().is_some_and(Json::is_object))
                    })
                    .map(Vec::as_slice)
                    .unwrap_or(std::slice::from_ref(&value)),
                _ => &[],
            };
            if !rows.is_empty() && rows.iter().take(101).all(Json::is_object) {
                let mut keys = vec![];
                for row in rows.iter().take(100) {
                    for k in row.as_object().unwrap().keys().take(13) {
                        if keys.len() < 13 && !keys.contains(k) {
                            keys.push(k.clone())
                        }
                    }
                }
                let raw = rows
                    .iter()
                    .take(101)
                    .map(|r| {
                        keys.iter()
                            .map(|k| match &r[k] {
                                Json::Null => String::new(),
                                Json::String(s) => s.clone(),
                                n => n.to_string(),
                            })
                            .collect()
                    })
                    .collect();
                return table("JSON", keys, raw, src, rows.len() > 100);
            }
            return text("JSON", src, "Structured text");
        }
    }
    for delimiter in [b'\t', b',', b';', b'|'] {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .delimiter(delimiter)
            .from_reader(src.as_bytes());
        let mut records = reader.records().take(102);
        let Some(Ok(cols)) = records.next() else {
            continue;
        };
        if cols.len() < 2 || cols.len() > 4096 || cols.iter().any(|s| s.trim().is_empty()) {
            continue;
        }
        let Ok(rows) = records
            .map(|r| r.map(|row| row.iter().map(String::from).collect::<Vec<_>>()))
            .collect::<std::result::Result<Vec<_>, _>>()
        else {
            continue;
        };
        if !rows.is_empty() {
            return table(
                if delimiter == b'\t' { "TSV" } else { "CSV" },
                cols.iter().map(String::from).collect(),
                rows,
                src,
                false,
            );
        }
    }
    text("Text", src, "UTF-8 text")
}
fn part(bytes: &[u8], path: &str) -> Option<String> {
    let mut cmd = Command::new("/usr/bin/bsdtar");
    cmd.args(["-xOf", "-", path]);
    String::from_utf8(run(cmd, bytes, 3)?).ok()
}
fn ocr(bytes: &[u8]) -> Option<String> {
    let mut cmd = Command::new("tesseract");
    cmd.args(["stdin", "stdout", "-l", "eng"]);
    String::from_utf8(run(cmd, bytes, 12)?)
        .ok()
        .filter(|s| !s.trim().is_empty())
}
fn pdf_tool(name: &str) -> Command {
    let base = std::env::var_os("EBO_PDF_BIN")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| "/opt/homebrew/bin".into());
    Command::new(base.join(name))
}

fn pdf(bytes: &[u8]) -> Json {
    let mut layout = pdf_tool("pdftotext");
    layout.args(["-layout", "-enc", "UTF-8", "-f", "1", "-l", "81", "-", "-"]);
    let decoded = run(layout, bytes, 5)
        .and_then(|s| String::from_utf8(s).ok())
        .map(|s| {
            s.split_terminator('\x0c')
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .or_else(|| pdf_extract::extract_text_from_mem_by_pages(bytes).ok())
        .unwrap_or_default();
    let mut pages = Vec::new();
    let mut preview = String::new();
    let mut scans = 0;
    let mut clipped = decoded.len() > 80;
    let mut remaining = 96000;
    for (i, mut s) in decoded.into_iter().take(80).enumerate() {
        if remaining == 0 {
            clipped = true;
            break;
        }
        let page = i + 1;
        let scan = s.trim().is_empty();
        if scan && scans < 3 {
            scans += 1;
            let mut raster = pdf_tool("pdftoppm");
            raster.args([
                "-png",
                "-singlefile",
                "-scale-to",
                "1600",
                "-f",
                &page.to_string(),
                "-l",
                &page.to_string(),
                "-",
            ]);
            s = run(raster, bytes, 4)
                .and_then(|png| ocr(&png))
                .unwrap_or_default();
        }
        if s.trim().is_empty() {
            clipped = true;
            continue;
        }
        let body = clip(&s, remaining);
        clipped |= s.chars().nth(remaining).is_some();
        remaining -= body.chars().count();
        preview.push_str(&format!("Page {page}\n{body}\n\n"));
        pages.push(json!({"number":page,"ocr":scan,"text":body}));
    }
    let note = if pages.is_empty() {
        "No readable text. Check the scan or permissions.".to_string()
    } else {
        format!(
            "{} pages read{}",
            pages.len(),
            if scans > 0 { " · OCR attempted" } else { "" }
        )
    };
    let mut v = text("PDF", &preview, &note);
    v["clipped"] = json!(clipped);
    v["previewClipped"] = json!(preview.chars().nth(24000).is_some());
    v["pages"] = json!(pages);
    v
}
fn decode(bytes: &[u8]) -> Json {
    if bytes.is_empty() {
        return empty("Empty", "Zero-byte file");
    }
    if bytes.starts_with(b"%PDF-") {
        return pdf(bytes);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        if let Some(sheet) = worksheet(bytes) {
            return sheet;
        }
        for (path, kind) in [
            ("word/document.xml", "DOCX"),
            ("content.xml", "OpenDocument"),
        ] {
            if let Some(xml) = part(bytes, path) {
                let doc = scraper::Html::parse_fragment(
                    &xml.replace("</w:p>", "\n").replace("</text:p>", "\n"),
                );
                let s = doc.root_element().text().collect::<String>();
                return text(kind, &s, "Document body");
            }
        }
        return empty(
            "ZIP",
            "Archive retained unopened after checking for supported documents",
        );
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[255, 216, 255])
        || bytes.starts_with(b"GIF8")
        || bytes.get(8..12) == Some(b"WEBP")
    {
        return match ocr(bytes) {
            Some(s) => text(
                "Image",
                &s,
                "Local English OCR · verify against the original",
            ),
            None => empty("Image", "No text recognized or OCR unavailable"),
        };
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        if !s
            .chars()
            .take(65536)
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t' | '\u{c}'))
        {
            return content(s);
        }
    }
    empty("Binary", "Original retained. No content decoder matched.")
}

// First worksheet, cached values only. Never evaluate formulas, macros or links.
fn worksheet(bytes: &[u8]) -> Option<Json> {
    use scraper::{Html, Selector};
    let xml = part(bytes, "xl/worksheets/sheet1.xml")?;
    let sheet = Html::parse_fragment(&xml);
    let shared = Html::parse_fragment(&part(bytes, "xl/sharedStrings.xml").unwrap_or_default());
    let dict = shared
        .select(&Selector::parse("si").ok()?)
        .map(|s| s.text().collect::<String>())
        .collect::<Vec<_>>();
    let cell = Selector::parse("c").ok()?;
    let val = Selector::parse("v, is").ok()?;
    let mut rows = Vec::new();
    let mut clipped = false;
    let mut size = 0;
    for row in sheet.select(&Selector::parse("row").ok()?).take(102) {
        let mut values = vec![];
        for c in row.select(&cell) {
            let pos = c
                .attr("r")?
                .bytes()
                .take_while(u8::is_ascii_uppercase)
                .take(4)
                .fold(0usize, |index, b| index * 26 + usize::from(b - b'A' + 1));
            if !(1..=12).contains(&pos) {
                clipped = true;
                continue;
            }
            if values.len() < pos {
                values.resize(pos, String::new())
            }
            let raw = c
                .select(&val)
                .next()
                .map(|node| node.text().collect::<String>())
                .unwrap_or_default();
            let value = if c.attr("t") == Some("s") {
                dict.get(raw.parse::<usize>().ok()?)?
            } else {
                &raw
            };
            if value.chars().nth(240).is_some() {
                clipped = true
            }
            values[pos - 1] = clip(value, 240)
        }
        size = size.max(values.len());
        rows.push(values);
    }
    if rows.len() < 2 || size == 0 {
        return None;
    }
    for r in &mut rows {
        r.resize(size, String::new())
    }
    let display = rows
        .iter()
        .map(|v| v.join("\t"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut result = table("XLSX", rows.remove(0), rows, &display, clipped);
    result["note"] = json!("Sheet 1 · raw cached values, first row used as headings");
    Some(result)
}
