use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn editor_session_uses_buffer_text_utf16_and_ordered_versions() {
    let uri = "file:///absent/work.rdfx";
    let messages = [
        json!({"id": 1, "method":"initialize", "params":{"capabilities":{
            "textDocument":{"documentSymbol":{"hierarchicalDocumentSymbolSupport":true}}
        }}}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{
            "uri":uri,"version":1,"languageId":"rdfx","text":"x = \"😀\" + .\r\nkept = 2."
        }}}),
        json!({"id": 2, "method":"textDocument/documentSymbol","params":{"textDocument":{"uri":uri}}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":4},
               "contentChanges":[{"text":"people = import(\"missing.rdfx\")."}]}}),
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
    let mut process = Command::new(env!("CARGO_BIN_EXE_rdfx"))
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
    let uri = "untitled:example.rdfx";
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
            "uri":uri, "version":1,"languageId":"rdfx","text":input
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
