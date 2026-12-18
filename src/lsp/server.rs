//! Zero-dependency LSP JSON-RPC 2.0 server loop and stdio entry point.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};

use crate::analysis::checker::CheckResult;
use crate::lsp::analysis::{analyze_document, completions_for, hover_at};
use crate::lsp::json::JsonValue;
use crate::lsp::protocol::{read_message, write_message};

/// Synchronous JSON-RPC 2.0 Language Server for Tython.
pub struct TythonLanguageServer<R, W>
{
    reader: R,
    writer: W,
    documents: HashMap<String, String>,
    results: HashMap<String, CheckResult>,
    shutdown_requested: bool,
    exit_code: i32,
}

impl<R: BufRead + Read, W: Write> TythonLanguageServer<R, W>
{
    /// Create a new language server reading from `reader` and writing to `writer`.
    pub fn new(reader: R, writer: W) -> Self
    {
        Self
        {
            reader, writer, documents: HashMap::new(), results: HashMap::new(),
            shutdown_requested: false, exit_code: 1,
        }
    }

    /// Read and dispatch JSON-RPC messages until `exit` or EOF, returning the exit code.
    pub fn serve(&mut self) -> i32
    {
        while let Some(msg) = read_message(&mut self.reader)
        {
            if !self.handle_message(&msg) { return self.exit_code; }
        }
        if self.shutdown_requested { 0 } else { self.exit_code }
    }

    fn send_reply(&mut self, msg_id: Option<&JsonValue>, field: &str, val: JsonValue)
    {
        let id = msg_id.cloned().unwrap_or(JsonValue::Null);
        let msg = JsonValue::obj(vec![("jsonrpc", JsonValue::Str("2.0".into())), ("id", id), (field, val)]);
        let _ = write_message(&mut self.writer, &msg);
    }

    fn publish_diagnostics(&mut self, uri: &str, diags: Vec<JsonValue>)
    {
        let params = JsonValue::obj(vec![("uri", JsonValue::Str(uri.into())), ("diagnostics", JsonValue::Array(diags))]);
        let msg = JsonValue::obj(vec![
            ("jsonrpc", JsonValue::Str("2.0".into())),
            ("method", JsonValue::Str("textDocument/publishDiagnostics".into())),
            ("params", params),
        ]);
        let _ = write_message(&mut self.writer, &msg);
    }

    fn analyze_and_publish(&mut self, uri: &str, text: &str)
    {
        self.documents.insert(uri.to_string(), text.to_string());
        let (res, lsp_diags) = analyze_document(uri, text);
        self.results.insert(uri.to_string(), res);
        self.publish_diagnostics(uri, lsp_diags);
    }

    /// Dispatch a single JSON-RPC message; return `false` when `exit` is received.
    pub fn handle_message(&mut self, msg: &JsonValue) -> bool
    {
        let method = msg.get("method").and_then(JsonValue::as_str).unwrap_or("");
        let msg_id = msg.get("id");
        let params = msg.get("params");
        if method == "initialize" { self.send_reply(msg_id, "result", initialize_payload()); return true; }
        if method == "initialized" { return true; }
        if method == "shutdown"
        {
            self.shutdown_requested = true;
            self.send_reply(msg_id, "result", JsonValue::Null);
            return true;
        }
        if method == "exit"
        {
            self.exit_code = if self.shutdown_requested { 0 } else { 1 };
            return false;
        }
        if self.handle_doc_notif(method, params) || self.handle_feature(method, msg_id, params) { return true; }
        if msg_id.is_some()
        {
            let err = JsonValue::obj(vec![
                ("code", JsonValue::Int(-32601)),
                ("message", JsonValue::Str(format!("Method not found: {method}"))),
            ]);
            self.send_reply(msg_id, "error", err);
        }
        true
    }

    fn handle_doc_notif(&mut self, method: &str, params: Option<&JsonValue>) -> bool
    {
        let td = params.and_then(|p| p.get("textDocument"));
        let uri = td.and_then(|t| t.get("uri")).and_then(JsonValue::as_str).unwrap_or("");
        match method
        {
            "textDocument/didOpen" =>
            {
                let text = td.and_then(|t| t.get("text")).and_then(JsonValue::as_str).unwrap_or("");
                self.analyze_and_publish(uri, text);
            }
            "textDocument/didChange" =>
            {
                let last = params.and_then(|p| p.get("contentChanges")).and_then(JsonValue::as_array)
                    .and_then(|a| a.last()).and_then(|c| c.get("text")).and_then(JsonValue::as_str);
                if let Some(txt) = last { self.analyze_and_publish(uri, txt); }
            }
            "textDocument/didSave" =>
            {
                let txt = params.and_then(|p| p.get("text")).and_then(JsonValue::as_str)
                    .map(str::to_string).or_else(|| self.documents.get(uri).cloned());
                if let Some(t) = txt { self.analyze_and_publish(uri, &t); }
            }
            "textDocument/didClose" =>
            {
                self.documents.remove(uri);
                self.results.remove(uri);
                self.publish_diagnostics(uri, Vec::new());
            }
            _ => return false,
        }
        true
    }

    fn handle_feature(&mut self, method: &str, msg_id: Option<&JsonValue>, params: Option<&JsonValue>) -> bool
    {
        let uri = params.and_then(|p| p.get("textDocument"))
            .and_then(|t| t.get("uri")).and_then(JsonValue::as_str).unwrap_or("");
        match method
        {
            "textDocument/hover" =>
            {
                let pos = params.and_then(|p| p.get("position"));
                let line = pos.and_then(|p| p.get("line")).and_then(JsonValue::as_i64).unwrap_or(0).max(0) as usize;
                let ch = pos.and_then(|p| p.get("character")).and_then(JsonValue::as_i64).unwrap_or(0).max(0) as usize;
                let hover = self.results.get(uri).and_then(|res|
                {
                    hover_at(res, self.documents.get(uri).map(String::as_str).unwrap_or(""), line, ch)
                });
                self.send_reply(msg_id, "result", hover.unwrap_or(JsonValue::Null));
                true
            }
            "textDocument/completion" =>
            {
                self.send_reply(msg_id, "result", JsonValue::Array(completions_for(self.results.get(uri))));
                true
            }
            _ => false,
        }
    }
}

fn initialize_payload() -> JsonValue
{
    let triggers = JsonValue::Array(vec![JsonValue::Str(".".into()), JsonValue::Str(":".into())]);
    let caps = JsonValue::obj(vec![
        ("textDocumentSync", JsonValue::Int(1)),
        ("hoverProvider", JsonValue::Bool(true)),
        ("completionProvider", JsonValue::obj(vec![("triggerCharacters", triggers)])),
    ]);
    let info = JsonValue::obj(vec![
        ("name", JsonValue::Str("tython-lsp".into())),
        ("version", JsonValue::Str(env!("CARGO_PKG_VERSION").into())),
    ]);
    JsonValue::obj(vec![("capabilities", caps), ("serverInfo", info)])
}

/// Run `TythonLanguageServer` over buffered standard `stdin` and `stdout` (16 MiB stack).
pub fn serve_stdio() -> i32
{
    let run = ||
    {
        let (stdin, stdout) = (io::stdin(), io::stdout());
        TythonLanguageServer::new(BufReader::new(stdin.lock()), BufWriter::new(stdout.lock())).serve()
    };
    match std::thread::Builder::new()
        .name("tython-lsp".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
    {
        Ok(handle) => handle.join().unwrap_or(1),
        Err(_) => run(),
    }
}
