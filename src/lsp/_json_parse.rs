//! Pure-std recursive-descent JSON parser supporting UTF-16 surrogates and escapes.

use std::collections::BTreeMap;

use crate::lsp::json::JsonValue;

struct Parser<'a>
{
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a>
{
    fn skip_ws(&mut self)
    {
        while self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> { self.bytes.get(self.pos).copied() }

    fn parse_value(&mut self) -> Result<JsonValue, String>
    {
        self.skip_ws();
        let Some(b) = self.peek() else { return Err("Unexpected end of JSON".to_string()); };
        match b
        {
            b'n' => self.parse_lit(b"null", JsonValue::Null),
            b't' => self.parse_lit(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_lit(b"false", JsonValue::Bool(false)),
            b'"' => self.parse_string().map(JsonValue::Str),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!("Unexpected byte '{}' at {}", b as char, self.pos)),
        }
    }

    fn parse_lit(&mut self, pat: &[u8], val: JsonValue) -> Result<JsonValue, String>
    {
        if self.bytes[self.pos..].starts_with(pat) { self.pos += pat.len(); return Ok(val); }
        Err(format!("Invalid literal at {}", self.pos))
    }

    fn parse_hex4(&mut self) -> Result<u16, String>
    {
        if self.pos + 4 > self.bytes.len() { return Err("Truncated \\u escape".to_string()); }
        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4]).map_err(|e| e.to_string())?;
        self.pos += 4;
        u16::from_str_radix(hex, 16).map_err(|_| format!("Invalid \\u hex '{hex}'"))
    }

    fn parse_string(&mut self) -> Result<String, String>
    {
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len()
        {
            let b = self.bytes[self.pos];
            if b == b'"' { self.pos += 1; return Ok(out); }
            if b == b'\\'
            {
                self.pos += 1;
                let Some(&esc) = self.bytes.get(self.pos) else { return Err("Unterminated escape".into()); };
                self.pos += 1;
                let ch_out = match esc
                {
                    b'"' => '"', b'\\' => '\\', b'/' => '/', b'b' => '\x08',
                    b'f' => '\x0c', b'n' => '\n', b'r' => '\r', b't' => '\t',
                    b'u' => self.parse_unicode_escape()?,
                    _ => return Err(format!("Invalid escape '\\{}'", esc as char)),
                };
                out.push(ch_out);
                continue;
            }
            if b < 0x20 { return Err("Unescaped control char in JSON string".to_string()); }
            let rest = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|e| e.to_string())?;
            let ch = rest.chars().next().ok_or_else(|| "Unexpected EOF".to_string())?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        Err("Unterminated JSON string".into())
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String>
    {
        let code = self.parse_hex4()?;
        if (0xD800..=0xDBFF).contains(&code)
        {
            if !self.bytes[self.pos..].starts_with(b"\\u") { return Err("Missing low surrogate".into()); }
            self.pos += 2;
            let low = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) { return Err("Invalid low surrogate".into()); }
            let cp = 0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
            return char::from_u32(cp).ok_or_else(|| "Invalid surrogate".into());
        }
        if (0xDC00..=0xDFFF).contains(&code) { return Err("Lone low surrogate".into()); }
        char::from_u32(code as u32).ok_or_else(|| "Invalid unicode scalar".into())
    }

    fn parse_digits(&mut self) -> bool
    {
        let before = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) { self.pos += 1; }
        self.pos > before
    }

    fn parse_number(&mut self) -> Result<JsonValue, String>
    {
        let start = self.pos;
        if self.peek() == Some(b'-') { self.pos += 1; }
        match self.peek()
        {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => { self.parse_digits(); }
            _ => return Err(format!("Invalid number at {start}")),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.')
        {
            is_float = true;
            self.pos += 1;
            if !self.parse_digits() { return Err("Invalid fraction".into()); }
        }
        if matches!(self.peek(), Some(b'e' | b'E'))
        {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) { self.pos += 1; }
            if !self.parse_digits() { return Err("Invalid exponent".into()); }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
        if !is_float { if let Ok(n) = slice.parse::<i64>() { return Ok(JsonValue::Int(n)); } }
        let f: f64 = slice.parse().map_err(|_| format!("Invalid float '{slice}'"))?;
        if !f.is_finite() { return Err("Non-finite JSON float".into()); }
        Ok(JsonValue::Float(f))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String>
    {
        self.pos += 1; self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') { self.pos += 1; return Ok(JsonValue::Array(items)); }
        loop
        {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek()
            {
                Some(b',') => self.pos += 1,
                Some(b']') => { self.pos += 1; return Ok(JsonValue::Array(items)); }
                _ => return Err("Expected ',' or ']'".into()),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String>
    {
        self.pos += 1; self.skip_ws();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') { self.pos += 1; return Ok(JsonValue::Object(map)); }
        loop
        {
            self.skip_ws();
            if self.peek() != Some(b'"') { return Err("Expected string key".into()); }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') { return Err("Expected ':'".into()); }
            self.pos += 1;
            map.insert(key, self.parse_value()?);
            self.skip_ws();
            match self.peek()
            {
                Some(b',') => self.pos += 1,
                Some(b'}') => { self.pos += 1; return Ok(JsonValue::Object(map)); }
                _ => return Err("Expected ',' or '}'".into()),
            }
        }
    }
}

/// Parse a JSON string into a `JsonValue`.
pub fn parse_json(input: &str) -> Result<JsonValue, String>
{
    let mut parser = Parser { bytes: input.as_bytes(), pos: 0 };
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() { return Err("Trailing characters".into()); }
    Ok(val)
}
