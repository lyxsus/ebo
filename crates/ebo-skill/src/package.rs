//! EBOB v1. All paths relative to one logical root. Both the producer and
//! the verifier link the complete static dependency graph without running it.
use crate::{Result, Spec, Table, hash, json};
use ebo_binary::Bytes;
use ebo_modules::{KindOfBinding, Program, Source};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAGIC: &[u8; 8] = b"EBOB\x01\r\n\x1a";
const HEADER: usize = 1 << 20;
pub const LIMIT: usize = 256 << 20;
const FILES: usize = 512;
type Entries = BTreeMap<String, Bytes>;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    path: String,
    sha256: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Blob {
    sha256: String,
    bytes: usize,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    manifest: String,
    files: Vec<File>,
    blobs: Vec<Blob>,
}

/// Reject path traversal, aliases, hidden files, device names and platform
/// separators before a host sees a name. The package has no link entries.
pub fn validate_path(name: &str) -> Result<()> {
    if name.len() > 512
        || name.split('/').any(|p| {
            let stem = p.split('.').next().unwrap().to_ascii_uppercase();
            p.is_empty()
                || p.len() > 160
                || p.starts_with('.')
                || p.ends_with('.')
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || (stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
    {
        return Err(format!("invalid portable package path {name:?}"));
    }
    Ok(())
}
fn validate_names(names: impl Iterator<Item = String>) -> Result<()> {
    let mut paths = BTreeMap::new();
    for name in names {
        validate_path(&name)?;
        for key in name
            .match_indices('/')
            .map(|(i, _)| &name[..i])
            .chain([name.as_str()])
        {
            let id = key.to_ascii_lowercase();
            let item = (key.to_owned(), key.len() == name.len());
            if let Some(old) = paths.insert(id, item.clone())
                && (old != item || item.1)
            {
                return Err(format!("duplicate or conflicting path {name:?}"));
            }
        }
    }
    Ok(())
}
fn relative(from: &str, request: &str) -> Result<String> {
    let mut parts = from.split('/').collect::<Vec<_>>();
    parts.pop();
    for part in request.split('/') {
        match part {
            "" => return Err("empty component in skill import".into()),
            "." => (),
            ".." => {
                parts.pop().ok_or("skill import escapes root")?;
            }
            x => parts.push(x),
        }
    }
    let name = parts.join("/");
    validate_path(&name)?;
    Ok(name)
}

fn source(name: &str, bytes: Bytes) -> Result<Source> {
    if name.ends_with(".safetensors") {
        return Source::binary(name, bytes);
    }
    if !name.ends_with(".ebo") || bytes.len() > 8 << 20 {
        return Err("expected .ebo source up to 8 MiB or .safetensors".into());
    }
    let text = std::str::from_utf8(bytes.as_slice()).map_err(|e| e.to_string())?;
    Ok(Source::new(name, text))
}

fn link(entry: &str, read: &mut impl FnMut(&str) -> Result<Bytes>) -> Result<Program> {
    let module = source(entry, read(entry)?)?;
    let program = Program::link(module, |from, request| {
        let path = relative(from, request)?;
        source(&path, read(&path)?)
    })
    .map_err(|e| e.to_string())?;
    for (name, arity) in [("kernel", 2), ("turn", 3)] {
        let Some(id) = program.module(0).locals.get(name) else {
            return Err(format!("missing {name} export in {entry}"));
        };
        let terminals = program.terminals(*id);
        if terminals.len() != 1
            || terminals.iter().any(|&i| {
                let b = program.binding(i);
                b.kind != KindOfBinding::Function
                    || b.parameters().len() != arity
                    || b.statement
                        .children()
                        .filter(|n| n.kind() == ebo_syntax::Kind::Parameters)
                        .count()
                        != 1
            })
        {
            return Err(format!(
                "expected one {name} function with {arity} arguments"
            ));
        }
    }
    for name in ["shape", "identifiers", "probeSeed", "probeCount"] {
        if !program.module(0).locals.contains_key(name) {
            return Err(format!("missing {name} export in {entry}"));
        }
    }
    Ok(program)
}

struct Contents {
    spec: Spec,
    table: Table,
    program: Program,
    reference: Program,
    files: Entries,
}

fn collect(manifest: &str, mut read: impl FnMut(&str) -> Result<Bytes>) -> Result<Contents> {
    if manifest.contains('/') || !manifest.ends_with(".json") {
        return Err("expected a root JSON manifest".into());
    }
    let mut files = Entries::new();
    let mut total = 0usize;
    let mut get = |name: &str| -> Result<Bytes> {
        validate_path(name)?;
        if let Some(old) = files.get(name) {
            return Ok(old.clone());
        }
        if files.len() >= FILES {
            return Err("too many files in skill".into());
        }
        let data = read(name)?;
        total = total
            .checked_add(data.len())
            .filter(|&n| n <= LIMIT)
            .ok_or("expanded skill exceeds byte budget")?;
        files.insert(name.to_string(), data.clone());
        Ok(data)
    };
    let spec = Spec::parse(get(manifest)?.as_slice())?;
    if get(&spec.origin.source)?.sha256() != spec.origin.sha256 {
        return Err("origin source digest mismatch".into());
    }
    let table = Table::parse(get(&spec.evidence)?.as_slice())?;
    table.matches(&spec)?;
    let program = link(&spec.entry, &mut get)?;
    let reference = link(&spec.origin.source, &mut get)?;
    let mut actual = BTreeSet::new();
    for module in program.modules().iter().chain(reference.modules()) {
        if let Some(a) = module.source.archive() {
            for (key, t) in a.tensors() {
                actual.insert((
                    module.source.location.clone(),
                    key.clone(),
                    t.dtype().to_string(),
                    t.shape().to_vec(),
                ));
            }
        }
    }
    let declared = spec
        .tensors
        .iter()
        .map(|r| {
            (
                r.path.clone(),
                r.name.clone(),
                r.dtype.clone(),
                r.shape.clone(),
            )
        })
        .collect::<BTreeSet<_>>();
    if actual != declared {
        return Err("tensor inventory, shape or dtype differs from the skill contract".into());
    }
    validate_names(files.keys().cloned())?;
    Ok(Contents {
        spec,
        table,
        program,
        reference,
        files,
    })
}

/// Archive identity includes raw source bytes and the exact manifest. No
/// clock, host paths, permissions, compression or implicit fetches.
pub fn pack(manifest: &str, read: impl FnMut(&str) -> Result<Bytes>) -> Result<Bytes> {
    let contents = collect(manifest, read)?;
    let mut payloads = BTreeMap::new();
    let mut files = Vec::new();
    for (path, data) in contents.files {
        let sha256 = data.sha256();
        payloads.entry(sha256.clone()).or_insert(data);
        files.push(File { path, sha256 })
    }
    let blobs = payloads
        .iter()
        .map(|(k, v)| Blob {
            sha256: k.clone(),
            bytes: v.len(),
        })
        .collect();
    let index = Index {
        manifest: manifest.into(),
        files,
        blobs,
    };
    let header = serde_json::to_vec(&index).map_err(|e| e.to_string())?;
    let size = 16 + header.len() + payloads.values().map(Bytes::len).sum::<usize>();
    if header.len() > HEADER || size > LIMIT {
        return Err("skill package exceeds byte budget".into());
    }
    let mut out = Vec::with_capacity(size);
    out.extend(MAGIC);
    out.extend((header.len() as u64).to_le_bytes());
    out.extend(header);
    for data in payloads.into_values() {
        out.extend(data.as_slice());
    }
    Ok(out.into())
}

/// The checked handle owns both linked programs and every byte they use.
/// Deserializing it cannot grant a graph reader or access to a neural model.
pub struct Package {
    id: String,
    index: Index,
    contents: Contents,
}
impl Package {
    pub fn verify(data: Bytes, expected: Option<&str>) -> Result<Self> {
        if data.len() > LIMIT {
            return Err("oversized skill".into());
        }
        let raw = data.as_slice();
        if raw.len() < 16 || !raw.starts_with(MAGIC) {
            return Err("bad EBOB signature or version".into());
        }
        let id = data.sha256();
        if expected.is_some_and(|pin| pin != id) {
            return Err("skill package digest differs from expected pin".into());
        }
        let n = u64::from_le_bytes(raw[8..16].try_into().unwrap());
        if n > HEADER as u64 || n as usize > raw.len() - 16 {
            return Err("invalid EBOB header length".into());
        }
        let mut pos = 16 + n as usize;
        let index: Index = json(&raw[16..pos])?;
        if index.files.len() > FILES
            || index.blobs.len() > FILES
            || serde_json::to_vec(&index).map_err(|e| e.to_string())? != raw[16..pos]
            || index
                .files
                .windows(2)
                .any(|pair| pair[0].path >= pair[1].path)
            || index
                .blobs
                .windows(2)
                .any(|pair| pair[0].sha256 >= pair[1].sha256)
        {
            return Err("expected canonical EBOB index with unique sorted entries".into());
        }
        validate_names(index.files.iter().map(|f| f.path.clone()))?;
        let mut blobs = BTreeMap::new();
        for blob in &index.blobs {
            let end = pos
                .checked_add(blob.bytes)
                .filter(|&n| n <= data.len())
                .ok_or("truncated EBOB payload")?;
            let bytes = data.slice(pos..end)?;
            if !hash(&blob.sha256) || bytes.sha256() != blob.sha256 {
                return Err(format!("content digest mismatch for {}", blob.sha256));
            }
            blobs.insert(&blob.sha256, bytes);
            pos = end;
        }
        if pos != data.len() {
            return Err("unclaimed bytes after EBOB payload".into());
        }
        let mut files = Entries::new();
        for file in &index.files {
            let bytes = blobs
                .get(&file.sha256)
                .ok_or("file references an absent blob")?;
            files.insert(file.path.clone(), bytes.clone());
        }
        if index
            .files
            .iter()
            .map(|f| &f.sha256)
            .collect::<BTreeSet<_>>()
            .len()
            != blobs.len()
        {
            return Err("unreferenced blob in skill".into());
        }
        let contents = collect(&index.manifest, |key| {
            files
                .remove(key)
                .ok_or_else(|| format!("missing packaged dependency {key}"))
        })?;
        if !files.is_empty() {
            return Err("unreferenced files in skill".into());
        }
        Ok(Self {
            id,
            index,
            contents,
        })
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn spec(&self) -> &Spec {
        &self.contents.spec
    }
    pub fn table(&self) -> &Table {
        &self.contents.table
    }
    pub fn program(&self) -> &Program {
        &self.contents.program
    }
    pub fn reference(&self) -> &Program {
        &self.contents.reference
    }
    pub fn files(&self) -> &BTreeMap<String, Bytes> {
        &self.contents.files
    }
    pub fn receipt(&self) -> serde_json::Value {
        serde_json::json!({"sha256":self.id,"manifest":self.index.manifest,"format":self.spec().format,"files":self.index.files,
        "blobs":self.index.blobs.len(),"cases":self.table().rows.len(),"origin":self.spec().origin,"bank":self.spec().bank.digest(),
        "checks":["canonical index","content digests","closed static imports","tensor contracts","complete finite evidence"],
        "executed":false})
    }
}

/// Independent, finite reference interpreter. Never evaluates packaged
/// source. The evidence is a claim until the source replay agrees.
impl Package {
    pub fn simulate(
        &self,
        bank: &crate::Bank,
        input: &crate::Input,
    ) -> Result<Vec<(Vec<usize>, Vec<i64>)>> {
        input.validate(self.spec())?;
        let bound = self.spec().bank.bind(bank)?;
        let mut state = input.state.clone();
        let mut payload = input.payload.clone();
        let mut trace = Vec::new();
        for &e in &input.events {
            let step = self.table().step(&state, e)?;
            payload = bound.apply(payload, &step.actions)?;
            state = step.next.clone();
            trace.push((state.clone(), payload.clone()));
        }
        Ok(trace)
    }
}
