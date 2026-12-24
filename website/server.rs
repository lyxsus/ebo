// Browser adapter compiled alongside the native Session implementation.
// Each worker owns its buffers. The host writes a JSON request, invokes
// dispatch and reads the response before issuing another request.
mod web {
    mod project {
        include!("project.rs");
    }
    use super::*;
    use ebo_modules::{Program, Source};
    use ebo_runtime::static_check;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Browser {
        session: Session,
        program: Option<Program>,
        file: String,
        revision: i32,
        diagnostics: Value,
        hints: Vec<Value>,
        descriptions: HashMap<ebo_modules::Site, String>,
    }

    impl Browser {
        fn publish(&mut self, uri: &str, text: &str) -> std::result::Result<Value, String> {
            let key = uri.parse::<Uri>().map_err(|_| "invalid URI")?;
            if let Some(doc) = self.session.open.get(&key) {
                if doc.analysis(&key).source() == text {
                    return Ok(doc.diagnostics(&key).params);
                }
            }
            self.revision += 1;
            let version = self.revision;
            let event = if self.session.open.contains_key(&key) {
                Notification::new(
                    "textDocument/didChange".into(),
                    json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}),
                )
            } else {
                Notification::new(
                    "textDocument/didOpen".into(),
                    json!({"textDocument":{"uri":uri,"languageId":"ebo","version":version,"text":text}}),
                )
            };
            let result = self
                .session
                .notification(event)
                .ok_or("document rejected")?;
            self.session.refreshes.clear();
            Ok(result.params)
        }

        fn update(&mut self, args: &Value) -> std::result::Result<(), String> {
            let uri = args["uri"].as_str().ok_or("missing uri")?;
            let text = args["source"].as_str().ok_or("missing text")?;
            if text.len() > 262144 {
                return Err("Editor limit is 256 KiB".into());
            }
            let key = uri.parse::<Uri>().map_err(|_| "invalid uri")?;
            let mut sources = HashMap::new();
            let files = &args["files"];
            if let Some((name, body)) = project::manifest(files, uri)
                && name != uri
            {
                sources.insert(name.to_owned(), body.to_owned());
            }
            let entry = project::configure(files, Source::new(uri, text))?;
            let linked = Program::link(entry, |from, request| {
                let source = project::module(files, from, request)?;
                if source.location != uri && source.location.ends_with(".ebo") {
                    sources.insert(source.location.clone(), source.text().to_owned());
                }
                Ok(source)
            });
            // On an incomplete line the linker may stop before reading
            // imports. Recover only the dependencies in parsed import nodes.
            if linked.is_err() {
                let mut queue = vec![(uri.to_owned(), text.to_owned())];
                let mut visited = std::collections::HashSet::new();
                while let Some((name, body)) = queue.pop() {
                    if !visited.insert(name.clone()) {
                        continue;
                    }
                    let parsed = ebo_syntax::parse(&body, Entry::Program);
                    for request in ebo_modules::requests(&parsed.root()).unwrap_or_default() {
                        if let Ok(source) = project::load(files, &name, &request.path)
                            && source.location != uri
                            && source.location.ends_with(".ebo")
                        {
                            sources.insert(source.location.clone(), source.text().to_owned());
                            queue.push((source.location.clone(), source.into_text()));
                        }
                    }
                }
            }
            if self.file != uri
                || self
                    .session
                    .open
                    .keys()
                    .any(|u| u.as_str() != uri && !sources.contains_key(u.as_str()))
            {
                self.session = Session::default();
            }
            self.file = uri.to_owned();
            for (name, body) in sources {
                self.publish(&name, &body)?;
            }
            self.diagnostics = self.publish(uri, text)?["diagnostics"].take();
            self.hints.clear();
            self.descriptions.clear();
            self.program = None;
            let file = self.session.open[&key].analysis(&key);
            let program = match linked {
                Ok(p) => p,
                Err(e) => {
                    if file.parse.diagnostics.is_empty() {
                        let mut coords = e.site.rsplitn(3, ':');
                        let col = coords
                            .next()
                            .and_then(|n| n.parse::<usize>().ok())
                            .unwrap_or(1);
                        let line = coords
                            .next()
                            .and_then(|n| n.parse::<usize>().ok())
                            .unwrap_or(1);
                        let pos = if coords.next() == Some(uri) {
                            let line = line.saturating_sub(1);
                            let c = text
                                .lines()
                                .nth(line)
                                .unwrap_or("")
                                .chars()
                                .take(col.saturating_sub(1))
                                .map(char::len_utf16)
                                .sum::<usize>();
                            Position::new(line as u32, c as u32)
                        } else {
                            Position::new(0, 0)
                        };
                        self.diagnostics.as_array_mut().unwrap().push(json!({"severity":1,"range":Range::new(pos,pos),"code":e.code,"message":e.to_string()}))
                    }
                    return Ok(());
                }
            };
            let info = static_check::analyze(&program);
            for (id, sort) in info.bindings {
                let binding = program.binding(id);
                let mut description = program.signature(id);
                if sort != "?" {
                    description.push_str(&format!(" · {sort}"));
                }
                let docs = program.documentation(id);
                if !docs.is_empty() {
                    description.push_str(&format!("\n{docs}"));
                }
                self.descriptions
                    .insert(program.declaration(id), description);
                if binding.owner != 0 || binding.annotation().is_some() || sort == "?" {
                    continue;
                }
                let token = binding
                    .statement
                    .children()
                    .filter(|n| n.kind() == ebo_syntax::Kind::Parameters)
                    .last();
                let span = token.map_or_else(|| binding.name.text_range(), |n| n.text_range());
                self.hints.push(
                    json!({"position":range(file,span).end,"label":format!(": {sort}"),"kind":1}),
                );
            }
            self.program = Some(program);
            Ok(())
        }

        fn handle(&mut self, args: Value) -> std::result::Result<Value, String> {
            if args["source"].is_string() {
                self.update(&args)?;
            }
            let method = args["method"].as_str().unwrap_or("analyze");
            let uri = self.file.parse::<Uri>().map_err(|_| "no document")?;
            if method == "analyze" {
                return Ok(json!({"diagnostics":self.diagnostics,"hints":self.hints}));
            }
            if method == "inlayHint" {
                return Ok(json!(self.hints));
            }
            let params = json!({"textDocument":{"uri":uri},"position":args["position"],"options":{"tabSize":4,"insertSpaces":true}});
            let response = self.session.request(Request::new(
                1.into(),
                format!("textDocument/{method}"),
                params,
            ));
            let mut value = response.response_result.map_err(|e| e.message)?;
            if method == "hover"
                && let Some(program) = &self.program
            {
                let pos: Position =
                    from_value(args["position"].clone()).map_err(|e| e.to_string())?;
                let file = self.session.open[&uri].analysis(&uri);
                if let Some(offset) = file.offset(pos.line as usize, pos.character as usize)
                    && let Some(usage) = program
                        .usages()
                        .into_iter()
                        .find(|u| u.site.module == 0 && u.site.range.contains(offset))
                    && let [site] = usage.definitions.as_slice()
                    && let Some(desc) = self.descriptions.get(site)
                {
                    let extra = value
                        .pointer("/contents/value")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    let text = if extra.is_empty() || desc.starts_with(extra) {
                        desc.clone()
                    } else {
                        format!("{desc}\n{extra}")
                    };
                    value = json!({"contents":{"kind":"plaintext","value":text}});
                }
            }
            Ok(value)
        }
    }

    thread_local! {
        static WEB:RefCell<Browser>=RefCell::new(Browser::default());
        static BUFFER:RefCell<Vec<u8>>=const{RefCell::new(Vec::new())};
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn reserve_input(len: usize) -> *mut u8 {
        BUFFER.with_borrow_mut(|buf| {
            buf.resize(len, 0);
            buf.as_mut_ptr()
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dispatch() -> *const u8 {
        BUFFER.with_borrow_mut(|buf| {
            let result = serde_json::from_slice(buf)
                .map_err(|e| e.to_string())
                .and_then(|args| WEB.with_borrow_mut(|web| web.handle(args)));
            *buf = serde_json::to_vec(&match result {
                Ok(v) => json!({"result":v}),
                Err(e) => json!({"error":e}),
            })
            .unwrap();
            buf.as_ptr()
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn response_len() -> usize {
        BUFFER.with_borrow(Vec::len)
    }
}
