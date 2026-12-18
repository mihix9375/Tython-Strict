"""JSON-RPC 2.0 Content-Length framing and file URI helpers for Tython LSP."""

import json
import os
from pathlib import Path
from typing import BinaryIO
from urllib.parse import unquote, urlparse


def _read_exact(stream: BinaryIO, length: int) -> bytes | None:
    """Read exactly length bytes from stream, or return None on premature EOF."""
    chunks: list[bytes] = []
    remaining = length
    while remaining > 0:
        chunk = stream.read(remaining)
        if not chunk:
            return None
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def read_message(stream: BinaryIO) -> dict[str, object] | None:
    """Read a single Content-Length framed JSON-RPC message from a binary stream."""
    content_length: int | None = None
    saw_header = False
    while True:
        raw_line = stream.readline()
        if not raw_line:
            return None
        line = raw_line.rstrip(b"\r\n")
        if not line:
            if not saw_header:
                continue
            break
        saw_header = True
        if b":" not in line:
            continue
        key, value = line.split(b":", 1)
        if key.strip().lower() == b"content-length":
            content_length = int(value.strip())

    if content_length is None:
        raise ValueError("Missing Content-Length header in LSP message")
    body = _read_exact(stream, content_length)
    if body is None:
        return None
    parsed: object = json.loads(body.decode("utf-8"))
    if not isinstance(parsed, dict):
        raise ValueError("LSP payload must be a JSON object")
    return {str(k): v for k, v in parsed.items()}


def write_message(stream: BinaryIO, payload: dict[str, object]) -> None:
    """Write a Content-Length framed JSON-RPC message to a binary stream."""
    body = json.dumps(payload, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    header = f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
    stream.write(header)
    stream.write(body)
    stream.flush()


def uri_to_path(uri: str) -> str:
    """Convert a file:// URI (including Windows file:///E:/... URIs) to a local path string."""
    parsed = urlparse(uri)
    if parsed.scheme != "file":
        return uri
    path = unquote(parsed.path)
    if parsed.netloc and parsed.netloc.lower() != "localhost":
        return f"//{parsed.netloc}{path}"
    if len(path) >= 3 and path[0] == "/" and path[1].isalpha() and path[2] == ":":
        return path[1:]
    return path


def path_to_uri(path: str) -> str:
    """Convert a local filesystem path string into a canonical file:// URI."""
    return Path(os.path.abspath(path)).as_uri()
