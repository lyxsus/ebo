//! Semantic requests use only the revisions supplied by the client.
//! Imports refer to open URIs. No filesystem reads, fetches or evaluation.
use super::{Session, range};
use ebo_modules::library;
use ebo_modules::{Problem, Program, Site, Source, Usage, requests};
use ebo_runtime::lang::editor;
use ebo_syntax::TextSize;
use lsp_server::{ErrorCode, Request, Response};
use lsp_types::{Position, TextDocumentPositionParams, Uri};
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
            "textDocument/rename" => self.rename(source, params.position, &req.params),
            method => self.navigate(source, params.position, method, &req.params),
        };
        match response {
            Ok(result) => Response::new_ok(req.id, result),
            Err(message) if req.method == "textDocument/rename" => {
                Response::new_err(req.id, ErrorCode::RequestFailed as i32, message)
            }
            Err(_) => Response::new_ok(req.id, Value::Null),
        }
    }

    fn place(&self, program: &Program, site: Site) -> Value {
        let location = &program.module(site.module).source.location;
        let uri = location.parse::<Uri>().unwrap();
        json!({"uri":uri,"range":range(self.open[&uri].analysis(&uri), site.range)})
    }

    /// The usages as `editor.ebo` reads them.
    fn usages(&self, program: &Program, usages: &[Usage]) -> Value {
        let usages = usages.iter().map(|u| {
            let place = |site: &Site| self.place(program, *site);
            let definitions: Vec<_> = u.definitions.iter().map(place).collect();
            json!([
                place(&u.site),
                u.declaration,
                u.site.module == 0,
                definitions
            ])
        });
        usages.collect()
    }

    fn navigate(
        &self,
        source: Source,
        position: Position,
        method: &str,
        params: &Value,
    ) -> Result<Value, String> {
        let clients = method == "textDocument/references";
        let program = self.linked(source, clients).map_err(|e| e.to_string())?;
        let usages = self.usages(&program, &program.usages());
        let declarations = params
            .pointer("/context/includeDeclaration")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        editor(
            "navigate",
            vec![json!(method), json!(position), usages, declarations.into()],
        )
    }

    fn rename(&self, source: Source, position: Position, params: &Value) -> Result<Value, String> {
        let program = self.linked(source, true).map_err(|e| e.to_string())?;
        let usages = program.usages();
        let found = self.usages(&program, &usages);
        let answer = editor("renamed", vec![json!(position), found])?;
        let Some(usage) = answer["value"].as_u64().map(|i| &usages[i as usize]) else {
            return Err(answer["message"].as_str().unwrap_or_default().into());
        };
        let new = params["newName"].as_str().ok_or("expected newName")?;
        let sites = program.rename(&usages, usage.definitions[0], new)?;
        let places = sites.into_iter().map(|site| self.place(&program, site));
        editor("edits", vec![places.collect(), new.into()])
    }

    fn complete(
        &self,
        mut source: Source,
        offset: TextSize,
        incomplete: bool,
    ) -> Result<Value, String> {
        let (before, after) = source.text().split_at(usize::from(offset));
        let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
        let arguments = vec![line.into(), after.into(), incomplete.into()];
        let answer = editor("completing", arguments)?;
        let size = |key: &str| answer[key].as_str().map_or(0, str::len);
        let start = before.len() - size("typed");
        let end = before.len() + size("rest");
        if let Some(text) = answer["text"][0].as_str() {
            let (before, after) = (&source.text()[..start], &source.text()[end..]);
            let text = format!("{before}{text}{after}");
            source.set_text(text);
        }
        let program = self.linked(source, false).map_err(|e| e.to_string())?;
        let start = TextSize::try_from(start).unwrap();
        let names = program.completions(0, start, answer["path"][0].as_str());
        let names = names.into_iter().map(|(label, detail)| {
            // The detail of a standard name is its signature or path.
            let doc = library::entry(&label)
                .filter(|d| d.signature.as_ref() == Some(&detail))
                .or_else(|| library::module(&detail).filter(|_| detail.contains("::")))
                .map(|d| d.comment.clone());
            json!([label, detail, Vec::from_iter(doc)])
        });
        editor("completions", vec![names.collect()])
    }
}
