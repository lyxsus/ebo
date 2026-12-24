//! Semantic requests use only the revisions supplied by the client.
//! Imports refer to open URIs. No filesystem reads, fetches or evaluation.
use super::{Session, range};
use ebo_modules::library;
use ebo_modules::{Problem, Program, Site, Source, requests};
use ebo_syntax::TextSize;
use lsp_server::{ErrorCode, Request, Response};
use lsp_types::{TextDocumentPositionParams, TextEdit, Uri};
use serde_json::{Value, from_value, json};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

pub(super) fn resolve(from: &str, path: &str) -> Option<String> {
    Url::parse(from)
        .ok()?
        .join(path)
        .ok()
        .map(|url| url.to_string())
}

impl Session {
    pub(super) fn linked(&self, entry: Source, clients: bool) -> Result<Program, Problem> {
        let entry = self
            .configured(entry.clone())
            .map_err(|e| entry.error("M001", Default::default(), e))?;
        let mut sources = Vec::new();
        if clients {
            // A rename initiated at an import use must also reach sibling
            // clients of the same export. Walk the open component both ways.
            let mut links = BTreeMap::<String, BTreeSet<String>>::new();
            for (uri, doc) in &self.open {
                let here = uri.as_str();
                for target in requests(&doc.analysis(uri).parse.root())
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|p| {
                        self.import_buffer(&entry.location, here, &p.path)
                            .ok()
                            .map(|s| s.location)
                    })
                {
                    links.entry(here.into()).or_default().insert(target.clone());
                    links.entry(target).or_default().insert(here.into());
                }
            }
            let mut seen = BTreeSet::new();
            let mut pending = vec![entry.location.clone()];
            while let Some(location) = pending.pop() {
                if seen.insert(location.clone()) {
                    pending.extend(links.remove(&location).unwrap_or_default());
                }
            }
            for (uri, doc) in &self.open {
                if uri.as_str() != entry.location && seen.contains(uri.as_str()) {
                    let source = Source::new(uri.as_str(), doc.analysis(uri).source())
                        .with_tree(doc.analysis(uri).parse.clone());
                    sources.push(
                        self.configured(source.clone())
                            .map_err(|e| source.error("M001", Default::default(), e))?,
                    );
                }
            }
            sources.sort_unstable_by(|a, b| a.location.cmp(&b.location));
        }
        let root = entry.location.clone();
        Program::link_with_clients(entry, sources, |from, request| {
            self.import_buffer(&root, from, request)
        })
    }

    pub(super) fn navigation(&self, req: Request) -> Response {
        let Ok(params) = from_value::<TextDocumentPositionParams>(req.params.clone()) else {
            return Response::new_err(
                req.id,
                ErrorCode::InvalidParams as i32,
                "expected a document and position".into(),
            );
        };
        let uri = params.text_document.uri;
        let Some(doc) = self.open.get(&uri) else {
            return Response::new_ok(req.id, Value::Null);
        };
        let file = doc.analysis(&uri);
        let Some(offset) = file.offset(
            params.position.line as usize,
            params.position.character as usize,
        ) else {
            return Response::new_err(
                req.id,
                ErrorCode::InvalidParams as i32,
                "invalid UTF-16 position".into(),
            );
        };
        let source = Source::new(uri.as_str(), file.source()).with_tree(file.parse.clone());
        let response = match req.method.as_str() {
            "textDocument/completion" => {
                self.complete(source, offset, !file.parse.diagnostics.is_empty())
            }
            method => self.navigate(source, offset, method, &req.params),
        };
        match response {
            Ok(result) => Response::new_ok(req.id, result),
            Err(message) if req.method == "textDocument/rename" => {
                Response::new_err(req.id, ErrorCode::RequestFailed as i32, message)
            }
            Err(_) => Response::new_ok(req.id, Value::Null),
        }
    }

    fn navigate(
        &self,
        source: Source,
        offset: TextSize,
        method: &str,
        params: &Value,
    ) -> Result<Value, String> {
        let clients = matches!(method, "textDocument/references" | "textDocument/rename");
        let program = self.linked(source, clients).map_err(|e| e.to_string())?;
        let usages = program.usages();
        let Some(usage) = usages
            .iter()
            .filter(|u| u.site.module == 0 && u.site.range.contains_inclusive(offset))
            .max_by_key(|u| u.site.range.start())
        else {
            if method == "textDocument/rename" {
                return Err("no lexical binding at this position".into());
            }
            return Ok(Value::Null);
        };
        let location = |site: Site| {
            let uri = program
                .module(site.module)
                .source
                .location
                .parse::<Uri>()
                .unwrap();
            let analysis = self.open[&uri].analysis(&uri);
            let range = range(analysis, site.range);
            (uri, range)
        };
        let as_json = |site: Site| {
            let (uri, span) = location(site);
            json!({"uri":uri,"range":span})
        };
        if method == "textDocument/definition" {
            return Ok(Value::Array(
                usage.definitions.iter().copied().map(as_json).collect(),
            ));
        }
        let [definition] = usage.definitions.as_slice() else {
            return Err("need one unambiguous binding".into());
        };
        if method == "textDocument/prepareRename" {
            return Ok(as_json(usage.site)["range"].clone());
        }
        if method == "textDocument/references" {
            let include = params
                .pointer("/context/includeDeclaration")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let references = usages
                .iter()
                .filter(|u| (include || !u.declaration) && u.definitions.contains(definition))
                .map(|u| as_json(u.site))
                .collect();
            return Ok(Value::Array(references));
        }
        let new = params["newName"].as_str().ok_or("expected newName")?;
        let mut changes = BTreeMap::<String, Vec<TextEdit>>::new();
        for site in program.rename(&usages, *definition, new)? {
            let (uri, span) = location(site);
            changes
                .entry(uri.as_str().to_owned())
                .or_default()
                .push(TextEdit::new(span, new.into()));
        }
        Ok(json!({"changes":changes}))
    }

    fn complete(
        &self,
        mut source: Source,
        offset: TextSize,
        incomplete: bool,
    ) -> Result<Value, String> {
        let at = usize::from(offset);
        let name = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let start = source.text()[..at].trim_end_matches(name).len();
        let end = source.text().len() - source.text()[at..].trim_start_matches(name).len();
        let typed = &source.text()[start..at];
        let qualifier = typed.rsplit_once("::").map(|(path, _)| path.to_owned());
        // Replace the partial path in a private copy so a missing suffix
        // cannot fail link before we can offer its legal export names.
        if qualifier.is_some() || incomplete {
            let suffix = if source.text()[end..].trim().is_empty() {
                "."
            } else {
                ""
            };
            let replacement = qualifier
                .as_deref()
                .filter(|s| {
                    s.is_empty()
                        || s.starts_with("src::")
                        || s.starts_with("project::")
                        || s.starts_with("packages::")
                })
                .unwrap_or("eboCursor");
            let (before, after) = (&source.text()[..start], &source.text()[end..]);
            let text = format!("{before}{replacement}{suffix}{after}");
            source.set_text(text);
        }
        let program = self.linked(source, false).map_err(|e| e.to_string())?;
        let names =
            program.completions(0, TextSize::try_from(start).unwrap(), qualifier.as_deref());
        Ok(Value::Array(
            names
                .into_iter()
                .map(|(label, detail)| {
                    // The detail of a standard name is its signature or path.
                    let doc = library::entry(&label)
                        .filter(|d| d.signature.as_ref() == Some(&detail))
                        .or_else(|| library::module(&detail).filter(|_| detail.contains("::")));
                    let mut item = json!({"label":label,"detail":detail});
                    if let Some(doc) = doc {
                        item["documentation"] = doc.comment.clone().into();
                    }
                    item
                })
                .collect(),
        ))
    }
}
