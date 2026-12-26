use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn editor_session_uses_buffer_text_utf16_and_ordered_versions() {
    let uri = "file:///absent/work.ebo";
    let messages = [
        json!({"id": 1, "method":"initialize", "params":{"capabilities":{
            "textDocument":{"documentSymbol":{"hierarchicalDocumentSymbolSupport":true}}
        }}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{
            "uri":uri,"version":1,"languageId":"ebo","text":"x = \"😀\" + .\r\nkept = 2."
        }}}),
        json!({"id": 2, "method":"textDocument/documentSymbol","params":{"textDocument":{"uri":uri}}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":4},
               "contentChanges":[{"text":"people = import(\"missing.ebo\")."}]}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},
               "contentChanges":[{"text":"stale = ."}]}}),
        json!({"id": 3, "method":"textDocument/documentSymbol","params":{"textDocument":{"uri":uri}}}),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}),
        json!({"id": 4, "method":"textDocument/documentSymbol","params":{"textDocument":{"uri":uri}}}),
        json!({"id": 5, "method":"shutdown"}),
        json!({"method":"exit"}),
    ];
    let received = exchange(messages);
    assert_eq!(received.len(), 8, "{received:#?}");
    assert_eq!(
        received[0]["result"]["capabilities"]["positionEncoding"],
        "utf-16"
    );
    let diagnostic = &received[1]["params"]["diagnostics"][0];
    assert_eq!(diagnostic["code"], "S001");
    assert_eq!(
        diagnostic["range"]["start"],
        json!({"line":0, "character":11})
    );
    let symbol = &received[2]["result"][0];
    assert_eq!(symbol["name"], "kept");
    assert_eq!(symbol["range"]["end"], json!({"line":1,"character":8}));
    assert_eq!(
        symbol["selectionRange"]["end"],
        json!({"line":1, "character":4})
    );
    assert_eq!(
        received[3]["params"],
        json!({"uri":uri, "version":4, "diagnostics":[]})
    );
    assert_eq!(received[4]["result"][0]["name"], "people");
    assert_eq!(received[5]["params"]["diagnostics"], json!([]));
    assert_eq!(received[6]["result"], Value::Null);
    assert_eq!(received[7]["id"], 5);
}

fn exchange(messages: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut process = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = process.stdin.take().unwrap();
    for mut message in messages {
        message["jsonrpc"] = json!("2.0");
        let text = message.to_string();
        write!(stdin, "Content-Length: {}\r\n\r\n{text}", text.len()).unwrap();
    }
    drop(stdin);
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data = String::from_utf8(output.stdout).unwrap();
    let mut wire = data.as_str();
    let mut received: Vec<Value> = Vec::new();
    while !wire.is_empty() {
        let (header, rest) = wire.split_once("\r\n\r\n").unwrap();
        let size = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        let (frame, rest) = rest.split_at(size);
        received.push(serde_json::from_str(frame).unwrap());
        wire = rest;
    }
    received
}

#[test]
fn formatting_uses_the_open_revision_utf16_and_the_cli_formatter() {
    let uri = "untitled:example.ebo";
    let params = json!({"textDocument":{"uri":uri},"options":{"tabSize":4,"insertSpaces":true}});
    let request = |id| json!({"id":id,"method":"textDocument/formatting","params":params});
    let change = |version, text| {
        json!({"method":"textDocument/didChange","params":{
            "textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]
        }})
    };
    let input = "a:Class.\r\nb p \"😀\".# end";
    let formatted = "a: Class.\r\nb p \"😀\". # end\r\n";
    let messages = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        request(2),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{
            "uri":uri, "version":1,"languageId":"ebo","text":input
        }}}),
        request(3),
        change(2, formatted),
        request(4),
        change(3, "a p ."),
        request(5),
        json!({"id":6,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let response = |id| &messages.iter().find(|r| r["id"] == json!(id)).unwrap()["result"];
    assert_eq!(
        response(1)["capabilities"]["documentFormattingProvider"],
        true
    );
    assert_eq!(response(2), &Value::Null);
    assert_eq!(
        response(3),
        &json!([{
            "newText":formatted,
            "range":{"start":{"line":0,"character":0},"end":{"line":1,"character":14}}
        }])
    );
    assert_eq!(response(4), &json!([]));
    assert_eq!(response(5), &Value::Null);
}

#[test]
fn formatting_separates_top_level_shapes_and_public_functions() {
    let uri = "untitled:paragraphs.ebo";
    let input = "shape A { x:Int }.\nshape B { y:Int }.\nhelper(x)=x.\npub query(x)=helper(x).\npub queryInput(x)=query(x).";
    let formatted = "shape A { x: Int }.\n\nshape B { y: Int }.\n\nhelper(x) = x.\n\npub query(x) = helper(x).\n\npub queryInput(x) = query(x).\n";
    let messages = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{
            "uri":uri,"version":1,"languageId":"ebo","text":input
        }}}),
        json!({"id":2,"method":"textDocument/formatting","params":{
            "textDocument":{"uri":uri},"options":{"tabSize":4,"insertSpaces":true}
        }}),
        json!({"id":3,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let result = &messages.iter().find(|r| r["id"] == json!(2)).unwrap()["result"];
    assert_eq!(result[0]["newText"], formatted);
}

#[test]
fn navigation_links_only_open_buffers_and_renames_resolved_references() {
    let lib = "file:///offline/lib.ebo";
    let app = "file:///offline/main.ebo";
    let sibling = "file:///offline/other.ebo";
    let module = ":: = <urn:x:>.\n# Public name\nThing = ::Thing.\nuseThing(Thing) = [Thing, ::Thing].\nlocal = Thing.\nother = constant.";
    let open = |uri: &str, text: &str| {
        json!({"method":"textDocument/didOpen","params":{"textDocument":{
            "uri":uri,"version":1,"languageId":"ebo","text":text
        }}})
    };
    let at = |uri: &str, line: u32, character: u32| json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
    let request = |id: i32, method: &str, mut params: Value| {
        if method == "references" {
            params["context"] = json!({"includeDeclaration":true});
        }
        if method == "rename" {
            params["newName"] = json!(match id {
                6 => "constant",
                7 => "local",
                _ => "Entity",
            });
        }
        json!({"id":id,"method":format!("textDocument/{method}"),"params":params})
    };
    let main = "lib = import(\"./lib.ebo\").\nlabel = \"😀\". x = lib::Thing.";
    let character = main
        .lines()
        .nth(1)
        .unwrap()
        .split("Thing")
        .next()
        .unwrap()
        .encode_utf16()
        .count() as u32;
    let messages = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        open(lib, module),
        open(app, main),
        open(sibling, r#"import {Thing} from "./lib.ebo". y = Thing."#),
        request(2, "definition", at(app, 1, character + 1)),
        request(3, "definition", at(lib, 3, 20)),
        request(4, "references", at(lib, 2, 1)),
        request(14, "prepareRename", at(lib, 2, 1)),
        request(5, "rename", at(app, 1, character)),
        request(6, "rename", at(lib, 2, 1)),
        request(7, "rename", at(lib, 2, 1)),
        request(8, "rename", at(lib, 2, 12)),
        request(9, "completion", at(app, 1, character)),
        request(10, "rename", at(lib, 3, 20)),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":app,"version":2},
            "contentChanges":[{"text":"lib = import(\"./lib.ebo\").\nx = lib::"}]}}),
        request(11, "completion", at(app, 1, 9)),
        json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":lib}}}),
        request(12, "completion", at(app, 1, 9)),
        json!({"id":13,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let reply = |id| messages.iter().find(|r| r["id"] == json!(id)).unwrap();
    assert_eq!(
        reply(1)["result"]["capabilities"]["renameProvider"]["prepareProvider"],
        true
    );
    assert_eq!(
        reply(14)["result"]["start"],
        json!({"line":2,"character":0})
    );
    assert_eq!(reply(2)["result"][0]["uri"], lib);
    assert_eq!(
        reply(2)["result"][0]["range"]["start"],
        json!({"line":2,"character":0})
    );
    assert_eq!(
        reply(3)["result"][0]["range"]["start"],
        json!({"line":3,"character":9})
    );
    assert_eq!(reply(4)["result"].as_array().unwrap().len(), 5);
    let changes = &reply(5)["result"]["changes"];
    assert_eq!(changes[lib].as_array().unwrap().len(), 2);
    assert_eq!(changes[app][0]["range"]["start"]["character"], character);
    assert_eq!(changes[app][0]["newText"], "Entity");
    assert_eq!(changes[sibling].as_array().unwrap().len(), 2);
    for id in [6, 7, 8] {
        assert!(reply(id)["error"]["message"].is_string(), "{}", reply(id));
    }
    for id in [9, 11] {
        let items = reply(id)["result"].as_array().unwrap();
        assert!(items.iter().any(|x| x["label"] == "Thing"));
        assert!(items.iter().any(|x| x["detail"] == "useThing(Thing)"));
        assert!(!items.iter().any(|x| x["label"] == "label"));
    }
    assert_eq!(
        reply(10)["result"]["changes"][lib]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(reply(12)["result"].is_null());
}

#[test]
fn static_checks_are_offline_and_buffer_proofs_are_recomputed_only_on_opt_in() {
    let uri = "file:///absent/validate.ebo";
    let ttl = "file:///absent/input.ttl";
    let src = r#":: = <urn:t:>.
sh:: = <http://www.w3.org/ns/shacl#>.
ctx = snapshot(load("./input.ttl"),infer:rdfsClosure).
promise = pattern(?s: Person) { q candidate ?s. }.
checkTypes(ctx,promise).
policy = graph { form { sh::targetClass Person; sh::property { sh::path email; sh::minCount 1 } }. }.
validate(ctx,policy)."#;
    let triple = "@prefix : <urn:t:> . :candidate <http://www.w3.org/2000/01/rdf-schema#range> :Person . :q :candidate :bo .";
    for opt_in in [false, true] {
        let mode = if opt_in { "openDocuments" } else { "off" };
        let pos = |line: u32, character: u32| json!({"line":line,"character":character});
        let hover = |id: u32, line: u32, c: u32| json!({"id":id,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":pos(line,c)}});
        let action = |id: u32| json!({"id":id,"method":"textDocument/codeAction","params":{"textDocument":{"uri":uri},"range":{"start":pos(6,1),"end":pos(6,1)},"context":{"diagnostics":[]}}});
        let edit = |version: u32, text: &str| json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":ttl,"version":version},"contentChanges":[{"text":text}]}});
        let received = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":src}}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":ttl,"version":1,"languageId":"turtle","text":triple}}}),
            hover(2, 2, 1),
            hover(3, 3, 23),
            hover(4, 6, 1),
            action(5),
            edit(2, &format!("{triple} :bo :email \"ok\" .")),
            hover(6, 6, 1),
            action(7),
            edit(3, "@prefix : <urn:t:> . :q :candidate :bo ."),
            hover(8, 3, 23),
            json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":ttl}}}),
            json!({"id":9,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        let result = |id: u32| &received.iter().find(|r| r["id"] == id).unwrap()["result"];
        let history: Vec<_> = received
            .iter()
            .filter(|r| r["params"]["uri"] == uri)
            .map(|r| {
                r["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|d| d["code"].as_str().unwrap())
                    .collect::<Vec<_>>()
            })
            .collect();
        if opt_in {
            assert_eq!(
                history,
                [
                    vec!["R003"],
                    vec!["V004"],
                    vec![],
                    vec!["E004"],
                    vec!["R003"]
                ]
            );
            for (id, expected) in [
                (2, "Inferred urn:t:bo"),
                (3, "established"),
                (4, "rdfs3"),
                (6, "0 violations"),
                (8, "unknown"),
            ] {
                assert!(
                    result(id).to_string().contains(expected),
                    "{id}: {}",
                    result(id)
                );
            }
            assert!(result(4).to_string().contains("#L6"));
            assert!(
                result(8).to_string().contains(ttl),
                "unknown hint links to the candidate source"
            );
            let links = result(5).as_array().unwrap();
            assert!(links.iter().all(|l| l["command"] == "ebo.openEvidence"));
            assert!(
                links
                    .iter()
                    .any(|l| l["arguments"][0]["uri"] == ttl && l["arguments"][0]["version"] == 1)
            );
            assert!(links.iter().any(|l| l["arguments"][0]["uri"] == uri
                && l["arguments"][0]["range"]["start"]["line"] == 5));
            assert_eq!(result(7), &json!([]));
        } else {
            assert_eq!(history.len(), 1);
            assert!(history[0].is_empty());
            assert!(result(3).to_string().contains("Deferred"));
            assert!(!result(2).to_string().contains("urn:t:bo"));
            // The library describes the call, and nothing read from the graph appears.
            let described = result(4).to_string();
            assert!(described.contains("validate(focus)"), "{described}");
            for evidence in ["rdfs3", "Evidence", "#L"] {
                assert!(!described.contains(evidence), "{described}");
            }
            assert_eq!(result(5), &json!([]));
        }
    }
}

#[test]
fn static_type_diagnostic_uses_utf16_and_reads_no_graph() {
    let uri = "file:///absent/types.ebo";
    let text = "x=\"😀\". wrong: Bool = x. g=load(\"absent.ttl\").";
    let r = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":text}}}),
        json!({"id":2,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let d = r[1]["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0]["code"], "T001");
    assert_eq!(
        d[0]["range"]["start"]["character"],
        text.split("Bool").next().unwrap().encode_utf16().count()
    );
}

#[test]
fn exact_hovers_follow_an_edit_and_keep_execution_opt_in() {
    let uri = "file:///absent/math.ebo";
    let src = "z=?x*?x.\np=reduce(z+z+?y,x:3).\nsol=solve((?n in Int)&(?n>2)).\nlaw=forall(Rational,x=>x/x==1).";
    for mode in ["off", "openDocuments"] {
        let hover = |id: u32, line: u32, character: u32| json!({"id":id,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character}}});
        let received = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":src}}}),
            hover(2, 1, 0),
            hover(3, 1, 3),
            hover(4, 2, 0),
            hover(5, 3, 0),
            json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":src.replace("x:3","x:4").replace(">2","==2")} ]}}),
            hover(6, 1, 0),
            hover(7, 2, 0),
            json!({"id":8,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        for (id, needle) in [
            (2, "18 + ?y"),
            (3, "reused 1×"),
            (4, "?n >= 3 over Int"),
            (5, "refuted over Rational"),
            (6, "32 + ?y"),
            (7, "?n = 2"),
        ] {
            let result = received.iter().find(|r| r["id"] == id).unwrap()["result"].to_string();
            assert_eq!(
                result.contains(needle),
                mode == "openDocuments",
                "{id} {mode} {result}"
            );
        }
    }
}

#[test]
fn live_policy_hovers_track_rejections_and_link_nested_witnesses_in_open_buffers() {
    let uri = "file:///absent/live.ebo";
    let text = ":: = <urn:rev:>.\ng=graph { q optedIn bo. bo { wrote paper,y }. }.\ns=snapshot(g,incremental:true,complete:[author]).\np=pattern(?r) {q optedIn ?r.}.\nw=pattern(?r,?w) {?r wrote ?w.}.\nb=pattern(?r) {q author ?r.}.\nx=watch(s,(p & atLeast(w,2,by:?r,distinct:?w))-b).\na=why(x,r:bo).\nv=cards(x,q).";
    let hover = |id: u32, line: u32| json!({"id":id,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":0}}});
    let edit = |version: u32, source: String| json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}});
    for mode in ["off", "openDocuments"] {
        let received = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":text}}}),
            hover(2, 6),
            hover(3, 7),
            hover(4, 8),
            edit(
                2,
                text.replace("wrote paper,y", "wrote y")
                    .replace("why(", "whyNot("),
            ),
            hover(5, 7),
            edit(
                3,
                text.replace("q optedIn bo.", "q optedIn bo. q author bo.")
                    .replace("why(", "whyNot("),
            ),
            hover(6, 7),
            edit(4, text.replace("incremental:true,", "")),
            json!({"id":7,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        for (id, needle) in [
            (2, "partitioned watch"),
            (3, "2 distinct ?w"),
            (3, "No match for b"),
            (3, "#L2"),
            (4, "1 eligible"),
            (5, "found 1"),
            (5, "urn:rev:y"),
            (6, "excluded by b"),
        ] {
            let result = received.iter().find(|r| r["id"] == id).unwrap()["result"].to_string();
            assert_eq!(
                result.contains(needle),
                mode == "openDocuments",
                "{id} {mode} {result}"
            );
        }
        assert!(received.iter().any(|r| {
            r["params"]["diagnostics"]
                .as_array()
                .is_some_and(|ds| ds.iter().any(|d| d["code"] == "J001"))
        }));
    }
}

#[test]
fn editor_exposes_read_plans_index_and_local_preview_only_with_opt_in() {
    let uri = "file:///closed/discovery.ebo";
    let src = r#":: = <urn:rev:>.
g=graph { q optedIn bo. }.
s=snapshot(g).
p=pattern(?r) { q optedIn ?r. }.
reads=compileQuery(s,p,[bo],varying:g).
layout=represent(reads,edits:"mutable").
stored=buildIndex(layout,s).
placement=place(reads,[[east,1,1,1,1]]).
result=preview(placement,s).
resolved=answer(result)."#;
    let hover = |id: u32, line: u32| json!({"id":id,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":1}}});
    for mode in ["off", "openDocuments"] {
        let output = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":src}}}),
            hover(2, 4),
            hover(3, 5),
            hover(4, 6),
            hover(5, 7),
            hover(6, 8),
            json!({"id":7,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        for (id, term) in [
            (2, "2 worlds"),
            (3, "2 states"),
            (4, "true"),
            (5, "host permission required"),
            (6, "Local preview"),
            (6, "true"),
        ] {
            let result = output.iter().find(|v| v["id"] == id).unwrap()["result"].to_string();
            assert_eq!(
                result.contains(term),
                mode == "openDocuments",
                "{id} {mode} {result}"
            );
        }
    }
}

#[test]
fn host_call_hovers_require_no_scorer_or_backward_authority() {
    let uri = "file:///closed/learn.ebo";
    let text = r#":: = <urn:rev:>.
ctx = snapshot(graph {w {author bo;topic graphs}.}).
p = pattern(?r,?t){?w {author ?r;topic ?t}.}.
pred = scoreGraph(ctx,p,s7).
labels = keyed(keys(pred),[1]).
step = trainGraph(ctx,p,s7,labels,1/32)."#;
    for mode in ["off", "openDocuments"] {
        let hover = |id: u32, line: u32| json!({"id":id,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":9}}});
        let output = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":text}}}),
            hover(2, 3),
            hover(3, 5),
            json!({"id":4,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        assert!(
            output[1]["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{output:?}"
        );
        for (id, reverse) in [(2, false), (3, true)] {
            let result = output.iter().find(|v| v["id"] == id).unwrap()["result"].to_string();
            assert!(result.contains("--model"), "{result}");
            assert_eq!(result.contains("--allow-backward"), reverse);
        }
    }
}

#[test]
fn tensor_hover_previews_are_bounded_and_opt_in() {
    let uri = "file:///absent/tensors.ebo";
    let src = "x: UInt2[2,2] = base64\"5A==\".";
    for mode in ["off", "openDocuments"] {
        let received = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":src}}}),
            json!({"id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":0,"character":0}}}),
            json!({"id":3,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        let text = received.iter().find(|r| r["id"] == 2).unwrap()["result"].to_string();
        assert!(text.contains("UInt2"), "{text}");
        assert_eq!(
            text.contains("[0,1,2,3]"),
            mode == "openDocuments",
            "{text}"
        );
    }
}

#[test]
fn lookup_hover_describes_the_checked_layout_only_when_enabled() {
    let uri = "file:///absent/finite.ebo";
    let src = "t: LookupTable = discoverTable([[0,0],[1,2]],[2],[3]).";
    for mode in ["off", "openDocuments"] {
        let received = exchange([
            json!({"id":1,"method":"initialize","params":{"capabilities":{},"initializationOptions":{"graphAccess":mode}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":src}}}),
            json!({"id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":0,"character":0}}}),
            json!({"id":3,"method":"shutdown"}),
            json!({"method":"exit"}),
        ]);
        let text = received.iter().find(|r| r["id"] == 2).unwrap()["result"].to_string();
        assert!(text.contains("LookupTable"), "{text}");
        assert_eq!(
            text.contains("field widths [2]"),
            mode == "openDocuments",
            "{text}"
        );
    }
}
#[test]
fn projections_public_reexports_and_shapes_navigate_without_opening_files() {
    let prefix = "file:///nowhere/geometry";
    let lib = format!("{prefix}/metrics.ebo");
    let pre = format!("{prefix}/prelude.ebo");
    let app = format!("{prefix}/src/main.ebo");
    let config = format!("{prefix}/package.ebo");
    let open = |uri: &str, text: &str| json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":text}}});
    let pos = |id: u32, method: &str, line: u32, ch: u32| json!({"id":id,"method":format!("textDocument/{method}"),"params":{"textDocument":{"uri":app},"position":{"line":line,"character":ch},"context":{"includeDeclaration":true}}});
    let src = "...std::rdf::prelude.\n...project::prelude.\n:: = <urn:x:>.\nx = energy(2).\nv = api::energy(3).\nk = (x: x,y: v).\nz = k::x.\nPerson = shape { name: String; other: Person* }.\nbo = view(Person,self[::bo]).\nlabel = bo::other::name.\nunit = { factor = 4. pub mul(x) = factor*x. }.\nresult = unit::mul(x).\nvalue = project::metrics::energy(4).\npath = bo::{other::{name}}.";
    let changes = |version: u32, text: &str| json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":app,"version":version},"contentChanges":[{"text":text}]}});
    let replies = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        open(
            &config,
            r#":: = <ebo:project/>. project: Package { name "demo"; version "1.0.0"; edition "2027" }."#,
        ),
        open(
            &lib,
            "hidden = 4.\n# Squared energy\npub energy(x) = x * x.\npub other = 6.",
        ),
        open(
            &pre,
            "pub ...src::metrics::{energy}.\npub api = src::metrics::{energy}.",
        ),
        open(&app, src),
        pos(2, "definition", 3, 7),
        pos(3, "definition", 4, 11),
        pos(4, "hover", 4, 11),
        pos(5, "definition", 6, 7),
        pos(6, "definition", 9, 21),
        pos(7, "definition", 11, 16),
        pos(8, "completion", 4, 10),
        pos(9, "completion", 9, 20),
        pos(10, "completion", 11, 16),
        pos(11, "definition", 12, 28),
        pos(12, "definition", 13, 21),
        pos(13, "references", 3, 7),
        changes(2, "x = project::metrics::"),
        pos(14, "completion", 0, 22),
        changes(3, "x = std::tensor::"),
        pos(15, "completion", 0, 17),
        changes(4, "x = project::metrics::hidden."),
        json!({"id":16,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let result = |id| &replies.iter().find(|r| r["id"] == json!(id)).unwrap()["result"];
    for id in [2, 3, 11] {
        assert_eq!(result(id)[0]["uri"], lib, "id={id} {:?}", result(id));
        assert_eq!(result(id)[0]["range"]["start"]["line"], 2);
    }
    assert!(
        result(4).to_string().contains("Squared energy"),
        "{}",
        result(4)
    );
    for (id, line) in [(5, 5), (6, 7), (7, 10), (12, 7)] {
        assert_eq!(result(id)[0]["uri"], app, "{id} {:?}", result(id));
        assert_eq!(result(id)[0]["range"]["start"]["line"], line)
    }
    let labels = |id| {
        result(id)
            .as_array()
            .unwrap_or_else(|| panic!("{id} {:?}", result(id)))
            .iter()
            .map(|r| r["label"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(8), ["energy"]);
    assert_eq!(labels(9), ["name", "other"]);
    assert_eq!(labels(10), ["mul"]);
    assert_eq!(labels(14), ["energy", "other"]);
    assert!(labels(15).contains(&"featurize"));
    assert!(
        result(13)
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["uri"] == pre)
    );
    assert!(
        replies
            .iter()
            .any(|v| v["params"]["diagnostics"].as_array().is_some_and(|d| d
                .iter()
                .any(|i| i["code"] == "M003" && i["message"].to_string().contains("private"))))
    );
}
#[test]
fn literal_resources_project_paths_and_open_package_entries_share_navigation() {
    let app = "file:///open/demo/main.ebo";
    let module = "file:///open/demo/math/lib.ebo";
    let pkg = "file:///open/demo/vendor/lib.ebo";
    let imported = "https://example.org/geometry.ebo";
    let logical = "file:///open/demo/people.ebo";
    let literal = "file:///open/demo/people";
    let open = |uri: &str, text: &str| json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":text}}});
    let src = r#"a = src::"./math/lib.ebo"::energy(2).
b = project::math::lib::energy(1).
c = packages::stats::predict(4).
d = src::<https://example.org/geometry.ebo>::"area"(4).
e = import("./math/lib.ebo").
f = src::people::logical.
g = src::"people"::exact."#;
    let pos = |id: u32, method: &str, line: usize, ch: usize| json!({"id":id,"method":format!("textDocument/{method}"),"params":{"textDocument":{"uri":app},"position":{"line":line,"character":ch}}});
    let def = |id, i, name: &str| {
        pos(
            id,
            "definition",
            i,
            src.lines().nth(i).unwrap().find(name).unwrap() + 1,
        )
    };
    let lit = r#"q = src::"./math/lib.ebo"::"#;
    let narrowed = "p = packages::stats::{predict}::";
    let change = |version: u32, text: &str| json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":app,"version":version},"contentChanges":[{"text":text}]}});
    let replies = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        open(
            "file:///open/demo/package.ebo",
            r#":: = <ebo:project/>. project: Package { name "demo"; version "1.0.0"; edition "2027"; dependencies [stats] }. stats: Dependency { source "./vendor"; version "^1" }."#,
        ),
        open(
            "file:///open/demo/vendor/package.ebo",
            r#":: = <ebo:project/>. project: Package { name "stats"; version "1.0.4"; edition "2027" }."#,
        ),
        open(pkg, "inner = 1.\npub predict(x) = x + inner.\npub fit = 0."),
        open(module, "inner = 1.\npub energy(x) = x * x."),
        open(imported, "inner = 1.\npub area(x) = x * x."),
        open(logical, "hidden = 2.\npub logical = 1."),
        open(literal, "hidden = 1.\npub exact = 2."),
        open(app, src),
        def(2, 0, "math"),
        def(3, 0, "energy"),
        def(4, 1, "lib"),
        def(5, 1, "energy"),
        def(6, 2, "stats"),
        def(7, 2, "predict"),
        def(8, 3, "example"),
        def(9, 3, "area"),
        def(10, 4, "math"),
        def(20, 5, "people"),
        def(21, 5, "logical"),
        def(22, 6, "people"),
        def(23, 6, "exact"),
        change(2, lit),
        pos(11, "completion", 0, lit.len()),
        change(3, narrowed),
        pos(12, "completion", 0, narrowed.len()),
        json!({"id":13,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let result = |id| &replies.iter().find(|r| r["id"] == json!(id)).unwrap()["result"];
    for (id, uri, line) in [
        (2, module, 0),
        (3, module, 1),
        (4, module, 0),
        (5, module, 1),
        (6, pkg, 0),
        (7, pkg, 1),
        (8, imported, 0),
        (9, imported, 1),
        (10, module, 0),
        (20, logical, 0),
        (21, logical, 1),
        (22, literal, 0),
        (23, literal, 1),
    ] {
        assert_eq!(result(id)[0]["uri"], uri, "id={id} {replies:?}");
        assert_eq!(result(id)[0]["range"]["start"]["line"], line, "id={id}");
    }
    for (id, name) in [(11, "energy"), (12, "predict")] {
        assert_eq!(result(id)[0]["label"], name, "id={id} {:?}", result(id));
        assert_eq!(result(id).as_array().unwrap().len(), 1);
    }
}

#[test]
fn inlay_types_are_range_scoped() {
    let uri = "file:///hints.ebo";
    let messages = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":"a = 7.\nb = true."}}}),
        json!({"id":2,"method":"textDocument/inlayHint","params":{"textDocument":{"uri":uri},"range":{"start":{"line":0,"character":0},"end":{"line":1,"character":0}}}}),
        json!({"id":3,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let reply = messages.iter().find(|r| r["id"] == 2).unwrap();
    assert_eq!(
        reply["result"],
        json!([{"position":{"line":0,"character":1},"kind":1,"label":": Int"}])
    );
}

#[test]
fn standard_names_show_their_documentation() {
    let uri = "file:///absent/text.ebo";
    let text = "...std::text::{replace}.\nx = replace(\"a\", \"a\", \"b\").\n";
    let at = |id: u32, method: &str, line: u32, character: u32| json!({"id":id,"method":method,"params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character}}});
    let received = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":text}}}),
        at(2, "textDocument/hover", 0, 16),
        at(3, "textDocument/hover", 1, 6),
        at(4, "textDocument/completion", 1, 7),
        json!({"id":5,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    for id in 2..=4 {
        let result = received.iter().find(|r| r["id"] == id).unwrap()["result"].to_string();
        assert!(result.contains("replace(text, before, after)"), "{result}");
        assert!(result.contains("Replace literal occurrences."), "{result}");
    }
}

#[test]
fn inlay_types_preserve_inferred_list_elements() {
    let uri = "file:///inferred.ebo";
    let messages = exchange([
        json!({"id":1,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"ebo","text":"...std::prelude.\na = map(x => x - 1 / 2, [1,2])."}}}),
        json!({"id":2,"method":"textDocument/inlayHint","params":{"textDocument":{"uri":uri},"range":{"start":{"line":1,"character":0},"end":{"line":2,"character":0}}}}),
        json!({"id":3,"method":"shutdown"}),
        json!({"method":"exit"}),
    ]);
    let reply = messages.iter().find(|r| r["id"] == 2).unwrap();
    assert_eq!(
        reply["result"],
        json!([{"position":{"line":1,"character":1},"kind":1,"label":": List(Rational)"}])
    );
}
