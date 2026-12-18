//! Pure-std minimal JSON value representation and serializer for LSP.

use std::collections::BTreeMap;
use std::fmt::Write as _;

pub use crate::lsp::_json_parse::parse_json;

/// Dynamic JSON value supporting all RFC 8259 primitives and containers.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue
{
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue
{
    /// Construct a `JsonValue::Object` from `(key, value)` pairs.
    pub fn obj(pairs: Vec<(&str, JsonValue)>) -> Self
    {
        let mut map = BTreeMap::new();
        for (k, v) in pairs { map.insert(k.to_string(), v); }
        Self::Object(map)
    }

    /// Look up a field when `self` is a JSON object.
    pub fn get(&self, key: &str) -> Option<&JsonValue>
    {
        match self
        {
            Self::Object(map) => map.get(key),
            _ => None,
        }
    }

    /// Return `true` if `self` is `JsonValue::Null`.
    pub fn is_null(&self) -> bool
    {
        matches!(self, Self::Null)
    }

    /// Return string slice if `self` is `JsonValue::Str`.
    pub fn as_str(&self) -> Option<&str>
    {
        match self
        {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Return `i64` if `self` is `JsonValue::Int`.
    pub fn as_i64(&self) -> Option<i64>
    {
        match self
        {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// Return `bool` if `self` is `JsonValue::Bool`.
    pub fn as_bool(&self) -> Option<bool>
    {
        match self
        {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Return slice if `self` is `JsonValue::Array`.
    pub fn as_array(&self) -> Option<&[JsonValue]>
    {
        match self
        {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Return map reference if `self` is `JsonValue::Object`.
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>>
    {
        match self
        {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    /// Serialize `self` into compact UTF-8 JSON without unnecessary whitespace.
    pub fn to_json_string(&self) -> String
    {
        let mut out = String::new();
        write_json_value(self, &mut out);
        out
    }
}

fn write_json_value(val: &JsonValue, out: &mut String)
{
    match val
    {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Int(n) => { let _ = write!(out, "{n}"); }
        JsonValue::Float(f) =>
        {
            if f.is_finite() { let _ = write!(out, "{f}"); }
            else { out.push_str("null"); }
        }
        JsonValue::Str(s) => write_json_str(s, out),
        JsonValue::Array(items) =>
        {
            out.push('[');
            for (idx, item) in items.iter().enumerate()
            {
                if idx > 0 { out.push(','); }
                write_json_value(item, out);
            }
            out.push(']');
        }
        JsonValue::Object(map) =>
        {
            out.push('{');
            for (idx, (k, v)) in map.iter().enumerate()
            {
                if idx > 0 { out.push(','); }
                write_json_str(k, out);
                out.push(':');
                write_json_value(v, out);
            }
            out.push('}');
        }
    }
}

fn write_json_str(s: &str, out: &mut String)
{
    out.push('"');
    for ch in s.chars()
    {
        match ch
        {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => { let _ = write!(out, "\\u{:04x}", c as u32); }
            c => out.push(c),
        }
    }
    out.push('"');
}
