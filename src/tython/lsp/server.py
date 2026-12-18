"""Zero-dependency LSP JSON-RPC server loop and stdio entry point for Tython."""

import sys
from typing import BinaryIO

from tython.checker import CheckResult
from tython.lsp.analysis import analyze_document, completions_for, hover_at
from tython.lsp.protocol import read_message, write_message


def _as_dict(val: object) -> dict[str, object]:
    """Coerce an arbitrary JSON value to a string-keyed dictionary."""
    if isinstance(val, dict):
        return {str(k): v for k, v in val.items()}
    return {}


def _as_str(val: object, default: str = "") -> str:
    """Coerce an arbitrary JSON value to a string."""
    return val if isinstance(val, str) else default


def _as_int(val: object, default: int = 0) -> int:
    """Coerce an arbitrary JSON value to an int (excluding bool)."""
    return val if isinstance(val, int) and not isinstance(val, bool) else default


class TythonLanguageServer:
    """Synchronous JSON-RPC 2.0 Language Server for Tython."""

    def __init__(self, in_stream: BinaryIO, out_stream: BinaryIO) -> None:
        """Initialize server streams and in-memory open-document tables."""
        self._in = in_stream
        self._out = out_stream
        self._documents: dict[str, str] = {}
        self._results: dict[str, CheckResult] = {}
        self._shutdown_requested = False
        self._exit_code = 1

    def serve(self) -> int:
        """Read and dispatch JSON-RPC messages until exit or EOF, returning exit code."""
        while True:
            msg = read_message(self._in)
            if msg is None:
                return 0 if self._shutdown_requested else self._exit_code
            if not self.handle_message(msg):
                return self._exit_code

    def _send_result(self, msg_id: object, result: object) -> None:
        """Write a JSON-RPC success response."""
        write_message(self._out, {"jsonrpc": "2.0", "id": msg_id, "result": result})

    def _send_error(self, msg_id: object, code: int, message: str) -> None:
        """Write a JSON-RPC error response."""
        write_message(
            self._out,
            {"jsonrpc": "2.0", "id": msg_id, "error": {"code": code, "message": message}},
        )

    def _publish_diagnostics(self, uri: str, diags: list[dict[str, object]]) -> None:
        """Send a textDocument/publishDiagnostics notification."""
        write_message(
            self._out,
            {
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "diagnostics": diags},
            },
        )

    def _analyze_and_publish(self, uri: str, text: str) -> None:
        """Store document text, type-check it, and publish diagnostics."""
        self._documents[uri] = text
        res, lsp_diags = analyze_document(uri, text)
        self._results[uri] = res
        self._publish_diagnostics(uri, lsp_diags)

    def handle_message(self, msg: dict[str, object]) -> bool:
        """Dispatch a single JSON-RPC message; return False when exit is received."""
        method = _as_str(msg.get("method"))
        msg_id = msg.get("id")
        params = _as_dict(msg.get("params"))

        if method == "initialize":
            self._send_result(msg_id, {
                "capabilities": {
                    "textDocumentSync": 1,
                    "hoverProvider": True,
                    "completionProvider": {"triggerCharacters": [".", ":"]},
                },
                "serverInfo": {"name": "tython-lsp", "version": "0.1.0"},
            })
            return True
        if method == "initialized":
            return True
        if method == "shutdown":
            self._shutdown_requested = True
            self._send_result(msg_id, None)
            return True
        if method == "exit":
            self._exit_code = 0 if self._shutdown_requested else 1
            return False

        if self._handle_document_notification(method, params):
            return True
        if self._handle_feature_request(method, msg_id, params):
            return True

        if msg_id is not None:
            self._send_error(msg_id, -32601, f"Method not found: {method}")
        return True

    def _handle_document_notification(
        self, method: str, params: dict[str, object]
    ) -> bool:
        """Handle textDocument/didOpen, didChange, didSave, and didClose notifications."""
        td = _as_dict(params.get("textDocument"))
        uri = _as_str(td.get("uri"))
        if method == "textDocument/didOpen":
            self._analyze_and_publish(uri, _as_str(td.get("text")))
            return True
        if method == "textDocument/didChange":
            changes = params.get("contentChanges")
            if isinstance(changes, list) and changes:
                last = _as_dict(changes[-1])
                if isinstance(last.get("text"), str):
                    self._analyze_and_publish(uri, str(last["text"]))
            return True
        if method == "textDocument/didSave":
            text_val = params.get("text")
            text = text_val if isinstance(text_val, str) else self._documents.get(uri)
            if text is not None:
                self._analyze_and_publish(uri, text)
            return True
        if method == "textDocument/didClose":
            self._documents.pop(uri, None)
            self._results.pop(uri, None)
            self._publish_diagnostics(uri, [])
            return True
        return False

    def _handle_feature_request(
        self, method: str, msg_id: object, params: dict[str, object]
    ) -> bool:
        """Handle textDocument/hover and textDocument/completion requests."""
        td = _as_dict(params.get("textDocument"))
        uri = _as_str(td.get("uri"))
        if method == "textDocument/hover":
            pos = _as_dict(params.get("position"))
            res = self._results.get(uri)
            text = self._documents.get(uri, "")
            hover = (
                hover_at(res, text, _as_int(pos.get("line")), _as_int(pos.get("character")))
                if res is not None
                else None
            )
            self._send_result(msg_id, hover)
            return True
        if method == "textDocument/completion":
            self._send_result(msg_id, completions_for(self._results.get(uri)))
            return True
        return False


def serve_stdio() -> int:
    """Run TythonLanguageServer over standard binary stdin/stdout."""
    return TythonLanguageServer(sys.stdin.buffer, sys.stdout.buffer).serve()
