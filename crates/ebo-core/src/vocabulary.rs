use crate::{
    Iri, Located,
    resolve::{Result, error},
};
use ebo_syntax::{Diagnostic, Kind, Node, Token};
use oxrdf::NamedNode;
use std::{collections::BTreeMap, sync::Arc};

fn iri(token: &Token, text: &str) -> Result<Iri> {
    NamedNode::new(text).map(Arc::new).map_err(|e| Diagnostic {
        code: "R002",
        range: token.text_range(),
        message: format!("invalid absolute IRI {text:?} ({e})"),
    })
}

/// Concrete IRI vocabularies shared by program and dataset lowering.
/// Names are resolved locally, without loading modules or dereferencing IRIs.
#[derive(Clone, Default)]
pub struct Vocabularies(pub(crate) BTreeMap<String, Iri>, BTreeMap<String, Iri>);

impl Vocabularies {
    /// The empty prefix denotes the explicitly declared default vocabulary.
    pub fn get(&self, prefix: &str) -> Option<&Iri> {
        self.0.get(prefix)
    }

    /// An explicit bare term import; never a prefix or runtime module.
    pub fn named_alias(&self, name: &str) -> Option<&Iri> {
        self.1.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Iri)> {
        self.0.iter().map(|(name, iri)| (name.as_str(), iri))
    }

    /// Register one checked namespace declaration. Duplicate names are
    /// diagnosed by the parser before either lowering path runs.
    pub fn declare(&mut self, node: &Node) -> Result<()> {
        if node.kind() != Kind::Namespace {
            return Err(error(node, "R001", "expected a vocabulary declaration"));
        }
        let prefix = node
            .children_with_tokens()
            .filter_map(|child| child.into_token())
            .find(|t| t.kind() == Kind::Name)
            .map(|t| t.text().to_owned())
            .unwrap_or_default();
        let token = node
            .last_token()
            .ok_or_else(|| error(node, "R001", "missing vocabulary IRI"))?;
        let text = token.text();
        let value = match token.kind() {
            Kind::Iri => iri(&token, &text[1..text.len() - 1])?,
            Kind::StringLit => {
                let value = serde_json::from_str::<String>(
                    &ebo_syntax::normalize_string_continuations(text),
                )
                .map_err(|e| error(node, "R002", format!("invalid vocabulary string ({e})")))?;
                iri(&token, &value)?
            }
            _ => return Err(error(node, "R001", "expected a concrete vocabulary IRI")),
        };
        if self.1.contains_key(&prefix) {
            return Err(error(
                node,
                "R001",
                format!("vocabulary prefix {prefix} conflicts with a named RDF import"),
            ));
        }
        self.0.insert(prefix, value);
        Ok(())
    }

    /// Bind selected local names to terms from an existing concrete
    /// vocabulary. This is strictly lexical: no module lookup, RDF assertion,
    /// graph access or dereference of the prefix IRI.
    pub fn declare_import(&mut self, node: &Node) -> Result<()> {
        if node.kind() != Kind::VocabularyImport {
            return Err(error(node, "R001", "expected a named RDF import"));
        }
        let source = node.last_token().unwrap();
        let prefix = source.text();
        let base =
            self.0.get(prefix).cloned().ok_or_else(|| {
                error(node, "R002", format!("no vocabulary declared for {prefix}"))
            })?;
        for name in ebo_syntax::labels(node) {
            let local = name.text();
            if self.0.contains_key(local)
                || self.1.contains_key(local)
                || matches!(
                    local,
                    "std" | "host" | "src" | "project" | "packages" | "self"
                )
            {
                return Err(Diagnostic {
                    code: "R001",
                    range: name.text_range(),
                    message: format!("conflicting named RDF import {local}"),
                });
            }
            let value = iri(&name, &format!("{}{local}", base.as_str()))?;
            self.1.insert(local.to_owned(), value);
        }
        Ok(())
    }

    /// Expand a reference by exact concatenation. No implicit base or separator.
    pub fn resolve(&self, node: &Node) -> Result<Located<Iri>> {
        let expected = || error(node, "R002", "expected a fixed RDF IRI in this position");
        let token = node
            .first_token()
            .filter(|_| node.kind() == Kind::Reference)
            .ok_or_else(expected)?;
        let text = token.text();
        let value = match token.kind() {
            Kind::Iri => iri(&token, &text[1..text.len() - 1])?,
            Kind::Name if self.named_alias(text).is_some() => {
                self.named_alias(text).unwrap().clone()
            }
            Kind::Name | Kind::Path => {
                let (prefix, suffix) = text.split_once("::").unwrap_or(("", text));
                if suffix.contains("::") {
                    return Err(error(
                        node,
                        "R001",
                        "chained lookups require module resolution",
                    ));
                }
                let base = self.0.get(prefix).ok_or_else(|| {
                    error(
                        node,
                        "R002",
                        format!("no vocabulary declared for {prefix}:: in {text}"),
                    )
                })?;
                iri(&token, &format!("{}{suffix}", base.as_str()))?
            }
            Kind::Capture => return Err(error(node, "R002", format!("unbound capture {text}"))),
            _ => return Err(expected()),
        };
        Ok(Located {
            value,
            range: token.text_range(),
        })
    }
}

/// A source locator is independent of its lexical namespace overrides.
pub fn resource_iri(location: &str) -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(url) = url::Url::from_file_path(location) {
        return url.into();
    }
    if NamedNode::new(location).is_ok() {
        return location.to_owned();
    }
    format!("urn:ebo:memory:{}", NEXT.fetch_add(1, Ordering::Relaxed))
}
impl Vocabularies {
    pub fn seed(&mut self, resource: &str) {
        let resource = resource_iri(resource);
        let base = resource.split('#').next().unwrap();
        let iri = NamedNode::new(format!("{base}#")).expect("validated resource IRI");
        self.0.entry(String::new()).or_insert_with(|| Arc::new(iri));
    }
}
