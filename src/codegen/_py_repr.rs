//! Python literal, string, bytes, and f-string formatting helpers.

use crate::codegen::expr_emit::emit_expr;
use crate::syntax::ast::{ExprKind, FStringPart};
use crate::types::{LiteralVal, Primitive};

/// Return the canonical Python runtime/annotation name for a `Primitive`.
pub fn prim_name(p: Primitive) -> &'static str
{
    match p
    {
        Primitive::Int => "int",
        Primitive::Float => "float",
        Primitive::Str => "str",
        Primitive::Bool => "bool",
        Primitive::Bytes => "bytes",
        Primitive::None => "None",
    }
}

/// Format a `str` using Python `repr()` single/double-quote and escape conventions.
pub fn py_repr_str(s: &str) -> String
{
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for ch in s.chars()
    {
        push_escaped_char(&mut out, ch, quote, false);
    }
    out.push(quote);
    out
}

/// Format a `bytes` string as a valid Python `b'...'` literal.
pub fn py_repr_bytes(s: &str) -> String
{
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 3);
    out.push('b');
    out.push(quote);
    for ch in s.chars()
    {
        let code = ch as u32;
        if code <= 0x7f
        {
            push_escaped_char(&mut out, ch, quote, true);
        }
        else if code <= 0xff
        {
            out.push_str(&format!("\\x{code:02x}"));
        }
        else
        {
            let mut buf = [0u8; 4];
            for b in ch.encode_utf8(&mut buf).as_bytes()
            {
                out.push_str(&format!("\\x{b:02x}"));
            }
        }
    }
    out.push(quote);
    out
}

/// Format a `LiteralVal` as a Python literal expression (`True`, `False`, `123`, `'abc'`).
pub fn py_repr_literal(val: &LiteralVal) -> String
{
    match val
    {
        LiteralVal::Bool(true) => "True".to_string(),
        LiteralVal::Bool(false) => "False".to_string(),
        LiteralVal::Int(n) => n.to_string(),
        LiteralVal::Str(s) => py_repr_str(s),
    }
}

/// Format an `ExprKind::FString` as a Python 3.12+ `f"..."` literal.
pub fn emit_fstring(parts: &[FStringPart]) -> String
{
    let mut out = String::from("f\"");
    for part in parts
    {
        match part
        {
            FStringPart::Literal(lit) => emit_fstring_lit(lit, &mut out),
            FStringPart::Interp { expr, conversion, fmt_spec } =>
            {
                let mut rendered = emit_expr(expr);
                if matches!(&expr.kind, ExprKind::Lambda { .. })
                {
                    rendered = format!("({rendered})");
                }
                out.push('{');
                if rendered.starts_with('{') { out.push(' '); }
                out.push_str(&rendered);
                if rendered.ends_with('}') { out.push(' '); }
                if let Some(conv) = conversion { out.push('!'); out.push(*conv); }
                if let Some(spec) = fmt_spec
                {
                    out.push(':');
                    out.push_str(spec);
                }
                out.push('}');
            }
        }
    }
    out.push('"');
    out
}

fn emit_fstring_lit(lit: &str, out: &mut String)
{
    let bytes = lit.as_bytes();
    let mut i = 0;
    while i < bytes.len()
    {
        if lit[i..].starts_with("\\N{")
        {
            if let Some(rel) = lit[i + 3..].find('}')
            {
                let name = &lit[i + 3..i + 3 + rel];
                let valid = !name.is_empty()
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-');
                if valid
                {
                    out.push_str(&lit[i..=i + 3 + rel]);
                    i += 4 + rel;
                    continue;
                }
            }
        }
        let ch = lit[i..].chars().next().unwrap_or('\0');
        if ch == '{' { out.push_str("{{"); }
        else if ch == '}' { out.push_str("}}"); }
        else { push_escaped_char(out, ch, '"', false); }
        i += ch.len_utf8();
    }
}

fn push_escaped_char(out: &mut String, ch: char, quote: char, ascii_only: bool)
{
    match ch
    {
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c if c == quote => { out.push('\\'); out.push(quote); }
        c if (c as u32) < 0x20 || (c as u32) == 0x7f || (ascii_only && !c.is_ascii()) =>
        {
            out.push_str(&format!("\\x{:02x}", c as u32));
        }
        c => out.push(c),
    }
}
