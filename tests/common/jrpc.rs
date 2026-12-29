//! JSON-RPC 2.0 framing helpers shared by CLI and LSP integration tests.

use std::io::Cursor;

use tython::lsp::json::JsonValue;
use tython::lsp::protocol::{read_message, write_message};

pub fn encode_frames(messages: &[JsonValue]) -> Vec<u8>
{
    let mut buf = Vec::new();
    for msg in messages { write_message(&mut buf, msg).unwrap(); }
    buf
}

pub fn decode_frames(data: &[u8]) -> Vec<JsonValue>
{
    let mut cur = Cursor::new(data);
    let mut out = Vec::new();
    while let Some(msg) = read_message(&mut cur) { out.push(msg); }
    out
}

pub fn req(id: i64, method: &str, params: JsonValue) -> JsonValue
{
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())),
        ("id", JsonValue::Int(id)),
        ("method", JsonValue::Str(method.into())),
        ("params", params),
    ])
}

pub fn jrpc_req(id: i64, method: &str, params: JsonValue) -> JsonValue
{
    req(id, method, params)
}

pub fn notif(method: &str, params: JsonValue) -> JsonValue
{
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())),
        ("method", JsonValue::Str(method.into())),
        ("params", params),
    ])
}
