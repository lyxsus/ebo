//! Small, offline language server. Documents come exclusively from the client.
mod navigation;
mod resources;
mod semantics;
use ebo_analysis::{Analysis, Database};
use ebo_syntax::{Entry, TextRange};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DocumentFormattingParams, DocumentSymbolParams, Position, Range, SymbolKind,
    TextDocumentSyncKind, TextEdit, Uri,
};
use serde_json::{Value, from_value, json};
use std::{
    collections::{HashMap, VecDeque},
    error::Error,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn range(analysis: &Analysis, range: TextRange) -> Range {
    let position = |offset| {
        let pos = analysis.position(offset).unwrap();
        Position::new((pos.line - 1) as u32, pos.utf16_column as u32)
    };
    Range::new(position(range.start()), position(range.end()))
}

struct Document {
    version: i32,
    database: Database,
    insights: Vec<semantics::Insight>,
}

impl Document {
    fn analysis(&self, uri: &Uri) -> &Analysis {
        self.database
            .analyze(Path::new(uri.as_str()), Entry::Program)
            .unwrap()
    }

    fn diagnostics(&self, uri: &Uri) -> Notification {
        let file = self.analysis(uri);
        let mut diagnostics: Vec<_> = file
            .parse
            .diagnostics
            .iter()
            .chain(file.lints())
            .map(|d| {
                json!({
                    "range": range(file, d.range),
                    "severity": if d.code.starts_with('L') { 2 } else { 1 },
                    "code": d.code, "source": "ebo", "message": d.message
                })
            })
            .collect();
        if uri.as_str().ends_with(".ttl") {
            diagnostics.clear()
        }
        diagnostics.extend(
            self.insights
                .iter()
                .filter_map(semantics::Insight::diagnostic),
        );
        Notification::new(
            "textDocument/publishDiagnostics".into(),
            json!({"uri":uri, "version":self.version, "diagnostics":diagnostics}),
        )
    }
}

#[derive(Default)]
struct Session {
    // URIs are opaque. Each buffer has a separate cache even for URIs that
    // would normalize to the same filesystem path.
    open: HashMap<Uri, Document>,
    hierarchical: bool,
    graphs: bool,
    refreshes: Vec<Notification>,
}

impl Session {
    fn notification(&mut self, event: Notification) -> Option<Notification> {
        match event.method.as_str() {
            "textDocument/didOpen" => {
                let doc = from_value::<DidOpenTextDocumentParams>(event.params)
                    .ok()?
                    .text_document;
                let mut database = Database::default();
                database.set_source(doc.uri.as_str(), doc.text);
                let file = Document {
                    version: doc.version,
                    database,
                    insights: Vec::new(),
                };
                self.open.insert(doc.uri.clone(), file);
                self.refresh(&doc.uri);
                Some(self.open[&doc.uri].diagnostics(&doc.uri))
            }
            "textDocument/didChange" => {
                let change: DidChangeTextDocumentParams = from_value(event.params).ok()?;
                let id = change.text_document;
                let file = self.open.get_mut(&id.uri)?;
                if id.version <= file.version
                    || change.content_changes.iter().any(|c| c.range.is_some())
                {
                    return None;
                }
                let text = change.content_changes.into_iter().next_back()?.text;
                file.database.set_source(id.uri.as_str(), text);
                file.version = id.version;
                self.refresh(&id.uri);
                Some(self.open[&id.uri].diagnostics(&id.uri))
            }
            "textDocument/didClose" => {
                let uri = from_value::<DidCloseTextDocumentParams>(event.params)
                    .ok()?
                    .text_document
                    .uri;
                self.open.remove(&uri)?;
                self.refresh(&uri);
                Some(Notification::new(
                    "textDocument/publishDiagnostics".into(),
                    json!({"uri":uri, "diagnostics":[]}),
                ))
            }
            _ => None,
        }
    }

    fn request(&self, req: Request) -> Response {
        if req
            .params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .is_some_and(|s| s.ends_with(".ttl"))
        {
            return Response::new_ok(req.id, Value::Null);
        }
        let uri = match req.method.as_str() {
            "textDocument/inlayHint" => return self.hints(req),
            "textDocument/hover" | "textDocument/codeAction" => return self.meaning(req),
            "textDocument/definition"
            | "textDocument/references"
            | "textDocument/prepareRename"
            | "textDocument/rename"
            | "textDocument/completion" => return self.navigation(req),
            "textDocument/foldingRange" => req
                .params
                .pointer("/textDocument/uri")
                .cloned()
                .map_or_else(|| from_value(Value::Null), from_value),
            "textDocument/documentSymbol" => {
                from_value::<DocumentSymbolParams>(req.params).map(|p| p.text_document.uri)
            }
            "textDocument/formatting" => {
                from_value::<DocumentFormattingParams>(req.params).map(|p| p.text_document.uri)
            }
            _ => return Response::new_err(req.id, ErrorCode::MethodNotFound as i32, req.method),
        };
        let Ok(uri) = uri else {
            return Response::new_err(
                req.id,
                ErrorCode::InvalidParams as i32,
                "invalid text document request parameters".into(),
            );
        };
        let Some(doc) = self.open.get(&uri) else {
            return Response::new_ok(req.id, Value::Null);
        };
        let file = doc.analysis(&uri);
        if req.method == "textDocument/foldingRange" {
            let mut spans = std::collections::BTreeSet::new();
            for n in file.parse.root().descendants().skip(1) {
                let r = range(file, n.text_range());
                if r.end.line > r.start.line + 1 {
                    spans.insert((r.start.line, r.end.line - 1));
                }
            }
            let folds: Vec<_> = spans
                .into_iter()
                .map(|(a, b)| json!({"startLine":a,"endLine":b}))
                .collect();
            return Response::new_ok(req.id, folds);
        }
        if req.method == "textDocument/formatting" {
            if !file.parse.diagnostics.is_empty() {
                return Response::new_ok(req.id, Value::Null);
            }
            let text = match ebo_runtime::lang::format(&file.parse) {
                Ok(text) => text,
                Err(d) => {
                    return Response::new_err(req.id, ErrorCode::InternalError as i32, d.message);
                }
            };
            let edits: Vec<_> = (text != file.source())
                .then(|| TextEdit::new(range(file, file.parse.root().text_range()), text))
                .into_iter()
                .collect();
            return Response::new_ok(req.id, edits);
        }
        let symbols: Vec<_> = file
            .definitions()
            .iter()
            .map(|symbol| {
                let name = range(file, symbol.range);
                let kind = if symbol.is_function {
                    SymbolKind::FUNCTION
                } else {
                    SymbolKind::CONSTANT
                };
                if self.hierarchical {
                    json!({"name":symbol.name, "kind":kind,
                    "range":range(file, symbol.definition_range), "selectionRange":name})
                } else {
                    json!({"name":symbol.name, "kind":kind,
                    "location":{"uri":uri, "range":name}})
                }
            })
            .collect();
        Response::new_ok(req.id, symbols)
    }
}

fn canceled(response: &Response, pending: &mut VecDeque<Message>) -> bool {
    let index = pending.iter().position(|message| {
        matches!(
            message, Message::Notification(n)
                if n.method == "$/cancelRequest" && n.params["id"] == json!(response.id)
        )
    });
    index.is_some_and(|i| pending.remove(i).is_some())
}

fn serve(connection: &Connection) -> Result<()> {
    let params = connection.initialize(json!({
        "positionEncoding":"utf-16",
        "textDocumentSync":{"openClose":true, "change":TextDocumentSyncKind::FULL},
        "documentSymbolProvider":true,"foldingRangeProvider":true,
        "documentFormattingProvider":true,
        "hoverProvider":true,
        "inlayHintProvider":true,
        "codeActionProvider":true,
        "definitionProvider":true,
        "referencesProvider":true,
        "renameProvider":{"prepareProvider":true},
        "completionProvider":{"triggerCharacters":[":"]}
    }))?;
    let mut session = Session {
        graphs: params
            .pointer("/initializationOptions/graphAccess")
            .and_then(Value::as_str)
            == Some("openDocuments"),
        hierarchical: params
            .pointer("/capabilities/textDocument/documentSymbol/hierarchicalDocumentSymbolSupport")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ..Session::default()
    };
    let mut pending = VecDeque::new();
    let mut shutdown = false;
    // Process edits and requests in wire order. A canceled request still gets
    // exactly one response. No reply can race a later revision of a document.
    while let Some(message) = pending
        .pop_front()
        .or_else(|| connection.receiver.recv().ok())
    {
        let reply = match message {
            Message::Notification(n) if n.method == "exit" => {
                return if shutdown {
                    Ok(())
                } else {
                    Err("exit without shutdown".into())
                };
            }
            Message::Request(req) if shutdown => Response::new_err(
                req.id,
                ErrorCode::InvalidRequest as i32,
                "server has shut down".into(),
            )
            .into(),
            Message::Request(req) if req.method == "shutdown" => {
                shutdown = true;
                Response::new_ok(req.id, ()).into()
            }
            Message::Request(req) => {
                let response = session.request(req);
                // Check work already delivered by the transport before publishing.
                pending.extend(connection.receiver.try_iter().take(32 - pending.len()));
                if canceled(&response, &mut pending) {
                    Response::new_err(
                        response.id,
                        ErrorCode::RequestCanceled as i32,
                        "canceled".into(),
                    )
                    .into()
                } else {
                    response.into()
                }
            }
            Message::Notification(n) if !shutdown => {
                let Some(reply) = session.notification(n) else {
                    continue;
                };
                reply.into()
            }
            _ => continue,
        };
        connection.sender.send(reply)?;
        for n in session.refreshes.drain(..) {
            connection.sender.send(n.into())?;
        }
    }
    Err("language client disconnected before exit".into())
}

/// Run the LSP transport on stdin and stdout. Reserve stdout for the protocol.
pub fn stdio() -> Result<()> {
    let (connection, threads) = Connection::stdio();
    serve(&connection)?;
    drop(connection);
    threads.join()?;
    Ok(())
}

impl Session {
    fn hints(&self, req: Request) -> Response {
        let Ok(params) = from_value::<lsp_types::InlayHintParams>(req.params) else {
            return Response::new_err(
                req.id,
                ErrorCode::InvalidParams as i32,
                "expected document and range".into(),
            );
        };
        let uri = params.text_document.uri;
        let mut out = Vec::new();
        if let Some(doc) = self.open.get(&uri) {
            let file = doc.analysis(&uri);
            if let Ok(p) = self.linked(
                ebo_modules::Source::new(uri.as_str(), file.source()).with_tree(file.parse.clone()),
                false,
            ) {
                let analysis = ebo_runtime::static_check::analyze(&p);
                let inside = |pos: Position| params.range.start <= pos && pos < params.range.end;
                for (id, sort) in analysis.bindings {
                    let b = p.binding(id);
                    if b.owner != 0
                        || sort == "?"
                        || b.annotation().is_some()
                        || b.kind != ebo_modules::KindOfBinding::Value
                    {
                        continue;
                    }
                    let pos = range(file, b.name.text_range()).end;
                    if inside(pos) {
                        out.push(json!({"position":pos,"label":format!(": {sort}"),"kind":1}))
                    }
                }
                for call in analysis.host_calls {
                    if call.site.module != 0 {
                        continue;
                    }
                    let pos = range(file, call.site.range).end;
                    if inside(pos) {
                        out.push(json!({"position":pos,"label":format!(" ! {}",call.operation),"tooltip":call.requirement()}))
                    }
                }
            }
        }
        Response::new_ok(req.id, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queued_cancellation_completes_once_and_does_not_cancel_the_next_request() {
        let (server, client) = Connection::memory();
        let uri = "untitled:test";
        let request = |id: i32, method: &str, params: Value| {
            client
                .sender
                .send(Request::new(id.into(), method.into(), params).into())
                .unwrap()
        };
        let notify = |method: &str, params: Value| {
            client
                .sender
                .send(Notification::new(method.into(), params).into())
                .unwrap()
        };
        request(0, "initialize", json!({"capabilities":{}}));
        notify("initialized", json!({}));
        notify(
            "textDocument/didOpen",
            json!({"textDocument":{
                "uri":uri, "languageId":"ebo", "version":1, "text":"ok = 1."
            }}),
        );
        let params = json!({"textDocument":{"uri":uri}});
        request(1, "textDocument/documentSymbol", params.clone());
        notify("$/cancelRequest", json!({"id":1}));
        request(2, "textDocument/documentSymbol", params);
        request(3, "shutdown", Value::Null);
        notify("exit", Value::Null);
        serve(&server).unwrap();
        let replies: Vec<_> = client
            .receiver
            .try_iter()
            .filter_map(|m| {
                if let Message::Response(r) = m {
                    Some(r)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[1].id, 1.into());
        assert_eq!(
            replies[1].response_result.as_ref().unwrap_err().code,
            ErrorCode::RequestCanceled as i32
        );
        assert_eq!(
            replies[2].response_result.as_ref().unwrap()[0]["location"]["uri"],
            uri
        );
    }
}
