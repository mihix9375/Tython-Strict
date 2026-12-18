//! Integration tests for pure-std Tython JSON-RPC 2.0 Language Server.

use std::collections::HashSet;
use std::io::Cursor;

use tython::lsp::json::{parse_json, JsonValue};
use tython::lsp::protocol::{path_to_uri, read_message, uri_to_path, write_message};
use tython::lsp::TythonLanguageServer;

fn encode_frames(messages: &[JsonValue]) -> Vec<u8>
{
    let mut buf = Vec::new();
    for msg in messages { write_message(&mut buf, msg).unwrap(); }
    buf
}

fn decode_frames(data: &[u8]) -> Vec<JsonValue>
{
    let mut cur = Cursor::new(data);
    let mut out = Vec::new();
    while let Some(msg) = read_message(&mut cur) { out.push(msg); }
    out
}

fn req(id: i64, method: &str, params: JsonValue) -> JsonValue
{
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())),
        ("id", JsonValue::Int(id)),
        ("method", JsonValue::Str(method.into())),
        ("params", params),
    ])
}

fn notif(method: &str, params: JsonValue) -> JsonValue
{
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())),
        ("method", JsonValue::Str(method.into())),
        ("params", params),
    ])
}

#[test]
fn test_json_roundtrip_and_escapes()
{
    let raw = r#"{"ok":true,"n":-42,"f":3.5,"arr":[null,false,"\u0041\uD83D\uDE00\n\t\"\\"]}"#;
    let parsed = parse_json(raw).expect("valid json");
    assert_eq!(parsed.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(parsed.get("n").and_then(JsonValue::as_i64), Some(-42));
    let arr = parsed.get("arr").and_then(JsonValue::as_array).unwrap();
    assert_eq!(arr[2].as_str(), Some("A\u{1F600}\n\t\"\\"));
    let re = parse_json(&parsed.to_json_string()).expect("roundtrip");
    assert_eq!(parsed, re);
}

#[test]
fn test_uri_to_path_and_path_to_uri()
{
    assert_eq!(uri_to_path("file:///E:/research/Tython/app.typy"), "E:/research/Tython/app.typy");
    assert_eq!(uri_to_path("file:///C:/my%20dir/sub/app.typy"), "C:/my dir/sub/app.typy");
    assert_eq!(uri_to_path("untitled:Untitled-1"), "untitled:Untitled-1");
    let uri = path_to_uri("E:/research/Tython/app.typy");
    assert!(uri.starts_with("file:///"));
    assert!(uri_to_path(&uri).to_lowercase().ends_with("research/tython/app.typy"));
}

#[test]
fn test_lsp_roundtrip_diagnostics_hover_completion_and_lifecycle()
{
    let uri = "file:///E:/research/Tython/sample.typy";
    let bad_src = "const x: int = \"bad\"\n";
    let good_src = concat!(
        "type UserId = int\n",
        "const COUNT: int = 42\n",
        "def greet(x: int) -> str:\n",
        "    const msg = \"hello\"\n",
        "    return msg\n",
        "const OUT = greet(COUNT)\n",
    );
    let td_uri = || JsonValue::obj(vec![("uri", JsonValue::Str(uri.into()))]);
    let pos = |l: i64, c: i64| JsonValue::obj(vec![("line", JsonValue::Int(l)), ("character", JsonValue::Int(c))]);
    let requests = vec![
        req(1, "initialize", JsonValue::obj(vec![])),
        notif("initialized", JsonValue::obj(vec![])),
        notif("textDocument/didOpen", JsonValue::obj(vec![
            ("textDocument", JsonValue::obj(vec![
                ("uri", JsonValue::Str(uri.into())),
                ("text", JsonValue::Str(bad_src.into())),
            ])),
        ])),
        notif("textDocument/didChange", JsonValue::obj(vec![
            ("textDocument", td_uri()),
            ("contentChanges", JsonValue::Array(vec![JsonValue::obj(vec![("text", JsonValue::Str(good_src.into()))])])),
        ])),
        req(2, "textDocument/hover", JsonValue::obj(vec![("textDocument", td_uri()), ("position", pos(1, 7))])),
        req(3, "textDocument/hover", JsonValue::obj(vec![("textDocument", td_uri()), ("position", pos(2, 5))])),
        req(4, "textDocument/hover", JsonValue::obj(vec![("textDocument", td_uri()), ("position", pos(4, 11))])),
        req(5, "textDocument/hover", JsonValue::obj(vec![("textDocument", td_uri()), ("position", pos(5, 17))])),
        req(6, "textDocument/completion", JsonValue::obj(vec![("textDocument", td_uri()), ("position", pos(5, 0))])),
        notif("textDocument/didClose", JsonValue::obj(vec![("textDocument", td_uri())])),
        req(7, "shutdown", JsonValue::Null),
        notif("exit", JsonValue::Null),
    ];

    let input = encode_frames(&requests);
    let mut output = Vec::new();
    let code = TythonLanguageServer::new(Cursor::new(input), &mut output).serve();
    assert_eq!(code, 0);

    let msgs = decode_frames(&output);
    let by_id = |id: i64| msgs.iter().find(|m| m.get("id").and_then(JsonValue::as_i64) == Some(id)).unwrap();
    let caps = by_id(1).get("result").unwrap().get("capabilities").unwrap();
    assert_eq!(caps.get("textDocumentSync").and_then(JsonValue::as_i64), Some(1));
    assert_eq!(caps.get("hoverProvider").and_then(JsonValue::as_bool), Some(true));
    let triggers = caps.get("completionProvider").unwrap().get("triggerCharacters").unwrap().as_array().unwrap();
    assert_eq!(triggers, &[JsonValue::Str(".".into()), JsonValue::Str(":".into())]);

    let pubs: Vec<&JsonValue> = msgs.iter()
        .filter(|m| m.get("method").and_then(JsonValue::as_str) == Some("textDocument/publishDiagnostics"))
        .collect();
    assert_eq!(pubs.len(), 3);
    let first = pubs[0].get("params").unwrap().get("diagnostics").unwrap().as_array().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].get("code").and_then(JsonValue::as_str), Some("TY204"));
    assert_eq!(first[0].get("range").unwrap().get("start").unwrap().get("line").and_then(JsonValue::as_i64), Some(0));
    assert!(pubs[1].get("params").unwrap().get("diagnostics").unwrap().as_array().unwrap().is_empty());
    assert!(pubs[2].get("params").unwrap().get("diagnostics").unwrap().as_array().unwrap().is_empty());

    let hover_val = |id: i64| by_id(id).get("result").unwrap().get("contents").unwrap().get("value").unwrap().as_str().unwrap();
    assert!(hover_val(2).contains("(const) COUNT: int"));
    assert!(hover_val(3).contains("def greet(x: int) -> str"));
    assert!(hover_val(4).contains("msg: str"));
    assert!(hover_val(5).contains("str"));

    let comp = by_id(6).get("result").unwrap().as_array().unwrap();
    let labels: HashSet<&str> = comp.iter().filter_map(|i| i.get("label").and_then(JsonValue::as_str)).collect();
    for expected in ["COUNT", "greet", "UserId", "int", "str", "const", "let", "interface", "match"]
    {
        assert!(labels.contains(expected), "Missing completion label {expected}");
    }
    assert!(by_id(7).get("result").unwrap().is_null());
}

#[test]
fn test_lsp_exit_without_shutdown_returns_one()
{
    let raw = encode_frames(&[notif("exit", JsonValue::Null)]);
    let mut out = Vec::new();
    let code = TythonLanguageServer::new(Cursor::new(raw), &mut out).serve();
    assert_eq!(code, 1);
}
