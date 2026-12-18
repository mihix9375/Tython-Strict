//! JSON-RPC 2.0 Content-Length framing and file URI conversion helpers.

use std::fmt::Write as _;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;

use crate::lsp::json::{parse_json, JsonValue};

/// Read a single `Content-Length` framed JSON-RPC message from `reader`.
pub fn read_message<R: BufRead + Read>(reader: &mut R) -> Option<JsonValue>
{
    let mut content_length: Option<usize> = None;
    let mut saw_header = false;
    let mut line_buf = Vec::new();
    loop
    {
        line_buf.clear();
        if reader.read_until(b'\n', &mut line_buf).ok()? == 0 { return None; }
        let mut end = line_buf.len();
        while end > 0 && matches!(line_buf[end - 1], b'\r' | b'\n') { end -= 1; }
        let trimmed = &line_buf[..end];
        if trimmed.is_empty()
        {
            if !saw_header { continue; }
            break;
        }
        saw_header = true;
        if let Some(colon) = trimmed.iter().position(|&b| b == b':')
        {
            let key = std::str::from_utf8(&trimmed[..colon]).ok()?.trim();
            if key.eq_ignore_ascii_case("content-length")
            {
                let val_str = std::str::from_utf8(&trimmed[colon + 1..]).ok()?.trim();
                content_length = val_str.parse::<usize>().ok();
            }
        }
    }
    let len = content_length?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).ok()?;
    let text = std::str::from_utf8(&body).ok()?;
    let parsed = parse_json(text).ok()?;
    if matches!(parsed, JsonValue::Object(_)) { Some(parsed) } else { None }
}

/// Write a `Content-Length` framed JSON-RPC message to `writer`.
pub fn write_message<W: Write>(writer: &mut W, payload: &JsonValue) -> io::Result<()>
{
    let body = payload.to_json_string();
    let bytes = body.as_bytes();
    write!(writer, "Content-Length: {}\r\n\r\n", bytes.len())?;
    writer.write_all(bytes)?;
    writer.flush()
}

/// Convert a `file://` URI (including Windows `file:///E:/...`) to a local path.
pub fn uri_to_path(uri: &str) -> String
{
    let Some(rest) = uri.strip_prefix("file://") else { return uri.to_string(); };
    let (netloc, raw_path) = match rest.find('/')
    {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let clean_raw = raw_path.split(['?', '#']).next().unwrap_or(raw_path);
    let path = percent_decode(clean_raw);
    if !netloc.is_empty() && !netloc.eq_ignore_ascii_case("localhost")
    {
        return format!("//{netloc}{path}");
    }
    let pb = path.as_bytes();
    if pb.len() >= 3 && pb[0] == b'/' && pb[1].is_ascii_alphabetic() && pb[2] == b':'
    {
        return path[1..].to_string();
    }
    path
}

/// Convert a local filesystem path string into a canonical `file://` URI.
pub fn path_to_uri(path: &str) -> String
{
    let p = Path::new(path);
    let abs = if p.is_absolute() { p.to_path_buf() }
    else { std::env::current_dir().unwrap_or_default().join(p) };
    let norm = abs.to_string_lossy().replace('\\', "/");
    let encoded = percent_encode_path(&norm);
    if encoded.starts_with('/') { format!("file://{encoded}") }
    else { format!("file:///{encoded}") }
}

fn percent_decode(input: &str) -> String
{
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len()
    {
        if bytes[i] == b'%' && i + 2 < bytes.len()
        {
            if let Some(val) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok().and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_path(path: &str) -> String
{
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes()
    {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/' | b':')
        {
            out.push(b as char);
        }
        else { let _ = write!(out, "%{b:02X}"); }
    }
    out
}
