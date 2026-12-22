//! Offline, relocatable Ebo sources. Bundle resolution has no host file reader.
use ebo_modules::content_id;
use std::fmt::Write;
type Result<T> = std::result::Result<T, String>;
use ebo_modules::{Profile, Program, Source};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub struct Unit {
    pub source: String,
    pub profile: String,
    pub components: Option<usize>,
}
#[derive(Serialize, Deserialize)]
pub struct Bundle {
    pub format: String,
    pub entry: String,
    pub units: BTreeMap<String, Unit>,
    pub edges: BTreeMap<String, BTreeMap<String, String>>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Bundle {
    fn source(&self, key: &str) -> Result<Source> {
        let u = self.units.get(key).ok_or("missing bundled source")?;
        let mut s = Source::new(key, u.source.clone()).with_profile(match u.profile.as_str() {
            "Auto" => Profile::Auto,
            "Explicit" => Profile::Explicit,
            "Legacy" => Profile::Legacy,
            _ => return Err("unknown edition".into()),
        });
        s.components = u.components;
        Ok(s)
    }
    pub fn link(&self) -> Result<Program> {
        if self.format != "ebo-source/1" {
            return Err("unsupported bundle".into());
        }
        Program::link(self.source(&self.entry)?, |from, path| {
            let k = self
                .edges
                .get(from)
                .and_then(|m| m.get(path))
                .ok_or("unbundled dependency")?;
            self.source(k)
        })
        .map_err(err)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub bundle: Bundle,
    pub sha256: String,
    pub api: String,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Artifact {
    Release(Release),
    Source(Bundle),
}
pub fn docs(p: &Program) -> Result<String> {
    let mut out = String::from(":: = <urn:ebo:api:>.\n");
    let entry = p.module(0);
    for name in entry.exports() {
        let choices = p.candidates(0, name);
        let [candidate] = choices.as_slice() else {
            return Err(format!("expected one declaration for {name}"));
        };
        let id = candidate.binding;
        let origin = &p.module(p.binding(id).owner).digest;
        let iri = content_id(format!("{}:{origin}:{name}", entry.digest).as_bytes());
        let lit = oxrdf::Literal::new_simple_literal;
        writeln!(out,"<urn:ebo:export:{iri}>: Declaration {{ name {}; signature {}; sourceDigest {}; documentation {} }}.",lit(name.to_owned()),lit(p.signature(id)),lit(origin.clone()),lit(p.documentation(id))).unwrap();
    }
    ebo_data::Dataset::parse(&out).map_err(|_| "generated interface is not RDF")?;
    Ok(out)
}
pub fn load(input: impl std::io::Read) -> Result<Program> {
    let artifact: Artifact = serde_json::from_reader(input).map_err(err)?;
    let b = match artifact {
        Artifact::Source(b) => b,
        Artifact::Release(r) => {
            if ebo_modules::content_id(&serde_json::to_vec(&r.bundle).map_err(err)?) != r.sha256
                || docs(&r.bundle.link()?)? != r.api
            {
                return Err("release integrity mismatch".into());
            }
            r.bundle
        }
    };
    b.link()
}
