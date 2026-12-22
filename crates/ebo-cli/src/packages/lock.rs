//! The lock is a canonical Ebo dataset. Absolute machine paths and timestamps
//! are deliberately absent. Root source is mutable, external bytes are pinned.
use super::{
    Result,
    manifest::{Document, iri, text},
    quote,
};
use ebo_modules::{Profile, content_id, standard};
use std::{collections::BTreeMap, fmt::Write};

const VOCAB: &str = "ebo:lock/";
const FORMAT: &str = "ebo-lock/1";
const POLICY: &str = "semver-highest-compatible/1";
pub const ROOT: &str = "project";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub source: String,
    pub revision: String,
    pub name: String,
    pub version: String,
    pub edition: String,
    pub entry: String,
    pub manifest: String,
}
impl Package {
    pub fn id(&self) -> String {
        let key = [
            self.source.as_str(),
            &self.revision,
            &self.version,
            &self.manifest,
            &self.entry,
        ]
        .join("\0");
        format!("p{}", content_id(key.as_bytes()))
    }
    pub fn profile(&self) -> Profile {
        match self.edition.as_str() {
            "legacy" => Profile::Legacy,
            "2027" => Profile::Explicit,
            _ => Profile::Auto,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub requested: String,
    pub target: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: String,
    pub components: Option<usize>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lock {
    pub packages: BTreeMap<String, Package>,
    pub bindings: BTreeMap<(String, String), Edge>,
    pub files: BTreeMap<String, String>,
    pub links: BTreeMap<(String, String), Link>,
}
impl Lock {
    pub fn url_pins(&self) -> Result<BTreeMap<String, String>> {
        let mut pins = BTreeMap::new();
        let mut record = |url: String, digest: &str| -> Result<()> {
            if let Some(old) = pins.insert(url.clone(), digest.to_owned())
                && old != digest
            {
                return Err(format!("conflicting pins at {url}"));
            }
            Ok(())
        };
        let web = |p: &Package| p.source.starts_with("https://") && p.revision.is_empty();
        for p in self
            .packages
            .values()
            .filter(|p| web(p) && !p.manifest.is_empty())
        {
            record(
                crate::host::remote(Some(&p.source), super::MANIFEST)?.to_string(),
                &p.manifest,
            )?;
        }
        for (name, sha) in &self.files {
            if name.starts_with("https://") {
                record(crate::host::remote(None, name)?.to_string(), sha)?;
            } else if let Some((id, path)) = name.split_once('/')
                && let Some(p) = self.packages.get(id)
                && web(p)
            {
                record(crate::host::remote(Some(&p.source), path)?.to_string(), sha)?;
            }
        }
        Ok(pins)
    }
    pub fn render(&self) -> String {
        let mut out = format!(
            ":: = <{VOCAB}>.\nlock: Lock {{ format {f}; stdlib {s}; resolver {r}; root project }}.\n",
            f = quote(FORMAT),
            s = quote(standard::REVISION),
            r = quote(POLICY)
        );
        for (id, p) in &self.packages {
            writeln!(out,"{id}: Package {{ name {}; version {}; edition {}; entry {}; source {}; revision {}; manifest {} }}.",
                quote(&p.name),quote(&p.version),quote(&p.edition),quote(&p.entry),quote(&p.source),quote(&p.revision),quote(&p.manifest)).unwrap();
        }
        for (i, ((from, alias), e)) in self.bindings.iter().enumerate() {
            writeln!(
                out,
                "binding{i}: Binding {{ owner {from}; alias {}; requirement {}; target {} }}.",
                quote(alias),
                quote(&e.requested),
                e.target
            )
            .unwrap();
        }
        for (i, (file, pin)) in self.files.iter().enumerate() {
            writeln!(
                out,
                "resource{i}: Resource {{ location {}; sha256 {} }}.",
                quote(file),
                quote(pin)
            )
            .unwrap();
        }
        for (i, ((from, path), link)) in self.links.iter().enumerate() {
            writeln!(
                out,
                "link{i}: Link {{ origin {}; request {}; destination {}; components {} }}.",
                quote(from),
                quote(path),
                quote(&link.target),
                quote(&link.components.unwrap_or(0).to_string())
            )
            .unwrap();
        }
        out
    }

    pub fn parse(src: &str) -> Result<Self> {
        let doc = Document::parse(src, VOCAB)?;
        let mut lock = Self::default();
        let header = doc.row("ebo:lock/lock")?;
        for (key, value) in [
            ("format", FORMAT),
            ("stdlib", standard::REVISION),
            ("resolver", POLICY),
        ] {
            if text(header, key)? != value {
                return Err(format!("stale lockfile: expected {key} {value}"));
            }
        }
        for (name, row) in doc.rows() {
            let id = name.strip_prefix(VOCAB).ok_or("invalid lock subject")?;
            let key = |s| text(row, s);
            let member = |k| {
                iri(row, k)?
                    .strip_prefix(VOCAB)
                    .map(str::to_owned)
                    .ok_or_else(|| "invalid lock reference".to_owned())
            };
            match member("type")?.as_str() {
                "Lock" => {}
                "Package" => {
                    let p = Package {
                        source: key("source")?,
                        revision: key("revision")?,
                        name: key("name")?,
                        version: key("version")?,
                        edition: key("edition")?,
                        entry: key("entry")?,
                        manifest: key("manifest")?,
                    };
                    if !p.manifest.is_empty() && !crate::host::valid_pin(&p.manifest) {
                        return Err(format!("invalid manifest digest for {id}"));
                    }
                    if id != ROOT && id != p.id() {
                        return Err(format!("package identity mismatch for {id}"));
                    }
                    lock.packages.insert(id.to_string(), p);
                }
                "Binding" => {
                    lock.bindings.insert(
                        (member("owner")?, key("alias")?),
                        Edge {
                            target: member("target")?,
                            requested: key("requirement")?,
                        },
                    );
                }
                "Resource" => {
                    let pin = key("sha256")?;
                    if !crate::host::valid_pin(&pin) {
                        return Err("invalid resource digest".into());
                    }
                    lock.files.insert(key("location")?, pin);
                }
                "Link" => {
                    let n = key("components")?
                        .parse::<usize>()
                        .map_err(|_| "invalid selector length")?;
                    lock.links.insert(
                        (key("origin")?, key("request")?),
                        Link {
                            target: key("destination")?,
                            components: (n != 0).then_some(n),
                        },
                    );
                }
                _ => return Err(format!("unexpected lock resource {name}")),
            }
        }
        if !lock.packages.contains_key(ROOT) || lock.render() != src {
            return Err(
                "invalid or noncanonical package.lock.ebo. Regenerate with ebo package fetch"
                    .into(),
            );
        }
        if lock.bindings.iter().any(|((owner, _), edge)| {
            !lock.packages.contains_key(owner) || !lock.packages.contains_key(&edge.target)
        }) {
            return Err("unknown package in alias binding".into());
        }
        // A direct URL and a package may name the same document. Their
        // pins must agree on first acquisition, updates and offline replay.
        lock.url_pins()?;
        Ok(lock)
    }
}
