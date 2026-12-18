"""Tests for Tython zero-dependency Language Server Protocol and CLI integration."""

import io
import os
import subprocess
import sys
from pathlib import Path

import pytest

from tython.cli import main
from tython.lsp import TythonLanguageServer
from tython.lsp.protocol import path_to_uri, read_message, uri_to_path, write_message


def _encode_frames(messages: list[dict[str, object]]) -> bytes:
    """Serialize a list of JSON-RPC messages into Content-Length frames."""
    buf = io.BytesIO()
    for msg in messages:
        write_message(buf, msg)
    return buf.getvalue()


def _decode_frames(data: bytes) -> list[dict[str, object]]:
    """Parse all Content-Length framed JSON-RPC messages from raw bytes."""
    buf = io.BytesIO(data)
    out: list[dict[str, object]] = []
    while (msg := read_message(buf)) is not None:
        out.append(msg)
    return out


def test_uri_to_path_and_path_to_uri() -> None:
    """Verify Windows file URI decoding, percent-unquoting, and non-file passthrough."""
    assert uri_to_path("file:///E:/research/Tython/app.typy") == "E:/research/Tython/app.typy"
    assert uri_to_path("file:///C:/my%20dir/sub/app.typy") == "C:/my dir/sub/app.typy"
    assert uri_to_path("untitled:Untitled-1") == "untitled:Untitled-1"
    uri = path_to_uri("E:/research/Tython/app.typy")
    assert uri.startswith("file:///")
    assert uri_to_path(uri).lower().endswith("research/tython/app.typy")


def test_lsp_roundtrip_diagnostics_hover_completion_and_lifecycle() -> None:
    """Verify full JSON-RPC round-trip: initialize, diagnostics, hover, completion, exit."""
    uri = "file:///E:/research/Tython/sample.typy"
    bad_src = 'const x: int = "bad"\n'
    good_src = (
        "type UserId = int\n"
        "const COUNT: int = 42\n"
        "def greet(x: int) -> str:\n"
        '    const msg = "hello"\n'
        "    return msg\n"
        "const OUT = greet(COUNT)\n"
    )
    requests: list[dict[str, object]] = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}},
        {"jsonrpc": "2.0", "method": "initialized", "params": {}},
        {
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "text": bad_src}},
        },
        {
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {"textDocument": {"uri": uri}, "contentChanges": [{"text": good_src}]},
        },
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 1, "character": 7}},
        },
        {
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 2, "character": 5}},
        },
        {
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 4, "character": 11}},
        },
        {
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 5, "character": 17}},
        },
        {
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/completion",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 5, "character": 0}},
        },
        {
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": {"textDocument": {"uri": uri}},
        },
        {"jsonrpc": "2.0", "id": 7, "method": "shutdown"},
        {"jsonrpc": "2.0", "method": "exit"},
    ]
    out_stream = io.BytesIO()
    exit_code = TythonLanguageServer(io.BytesIO(_encode_frames(requests)), out_stream).serve()
    assert exit_code == 0

    msgs = _decode_frames(out_stream.getvalue())
    init_res = next(m for m in msgs if m.get("id") == 1)["result"]
    assert isinstance(init_res, dict)
    caps = init_res["capabilities"]
    assert caps["textDocumentSync"] == 1
    assert caps["hoverProvider"] is True
    assert caps["completionProvider"] == {"triggerCharacters": [".", ":"]}

    pub_diags = [m for m in msgs if m.get("method") == "textDocument/publishDiagnostics"]
    assert len(pub_diags) == 3
    first_diags = pub_diags[0]["params"]["diagnostics"]
    assert len(first_diags) == 1
    assert first_diags[0]["code"] == "TY204"
    assert first_diags[0]["range"]["start"]["line"] == 0
    assert pub_diags[1]["params"]["diagnostics"] == []
    assert pub_diags[2]["params"]["diagnostics"] == []

    h_const = next(m for m in msgs if m.get("id") == 2)["result"]["contents"]["value"]
    assert "(const) COUNT: int" in h_const
    h_fn = next(m for m in msgs if m.get("id") == 3)["result"]["contents"]["value"]
    assert "def greet(x: int) -> str" in h_fn
    h_local = next(m for m in msgs if m.get("id") == 4)["result"]["contents"]["value"]
    assert "msg: str" in h_local
    h_call = next(m for m in msgs if m.get("id") == 5)["result"]["contents"]["value"]
    assert "str" in h_call

    comp_items = next(m for m in msgs if m.get("id") == 6)["result"]
    labels = {item["label"] for item in comp_items}
    expected = {"COUNT", "greet", "UserId", "int", "str", "const", "let", "interface", "match"}
    assert expected <= labels
    assert next(m for m in msgs if m.get("id") == 7)["result"] is None


def test_lsp_exit_without_shutdown_returns_one() -> None:
    """Verify exit without prior shutdown returns exit code 1."""
    raw = _encode_frames([{"jsonrpc": "2.0", "method": "exit"}])
    code = TythonLanguageServer(io.BytesIO(raw), io.BytesIO()).serve()
    assert code == 1


def test_cli_lsp_help_and_subprocess_stdio(capsys: pytest.CaptureFixture[str]) -> None:
    """Verify 'tython lsp --help' and live subprocess pipe exchange."""
    with pytest.raises(SystemExit) as exc:
        main(["lsp", "--help"])
    assert exc.value.code == 0
    assert "--stdio" in capsys.readouterr().out

    env = dict(os.environ)
    env["PYTHONPATH"] = str(Path("E:/research/Tython/src"))
    proc = subprocess.Popen(
        [sys.executable, "-m", "tython.cli", "lsp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
    )
    assert proc.stdin is not None and proc.stdout is not None
    write_message(proc.stdin, {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})
    init_reply = read_message(proc.stdout)
    assert init_reply is not None and init_reply["id"] == 1

    write_message(
        proc.stdin,
        {
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": "file:///E:/a.typy", "text": "const n = 1\n"}},
        },
    )
    diag_note = read_message(proc.stdout)
    assert diag_note is not None
    assert diag_note["method"] == "textDocument/publishDiagnostics"
    assert diag_note["params"]["diagnostics"] == []

    write_message(proc.stdin, {"jsonrpc": "2.0", "id": 2, "method": "shutdown"})
    shut_reply = read_message(proc.stdout)
    assert shut_reply is not None and shut_reply["result"] is None
    write_message(proc.stdin, {"jsonrpc": "2.0", "method": "exit"})
    proc.stdin.close()
    assert proc.wait(timeout=5) == 0
