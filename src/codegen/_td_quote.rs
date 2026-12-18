//! Functional `TypedDict` key validation and forward-ref quoting (#6).

use std::collections::BTreeSet;

use crate::codegen::_py_repr::py_repr_str;
use crate::codegen::type_emit::{ShapeField, TypeEmitContext};
use crate::syntax::token::is_hard_keyword;

const BUILTIN_RT_TYPES: &[&str] = &[
    "int", "float", "str", "bool", "bytes", "None", "object",
    "list", "set", "dict", "tuple", "type",
];

/// Render a `TypedDict` class or functional definition from normalized `ShapeField` entries.
pub fn emit_typed_dict_lines(
    name: &str,
    type_params: &[String],
    fields: &[ShapeField],
    ctx: &mut TypeEmitContext<'_>,
) -> Vec<String>
{
    ctx.needed_typing.insert("TypedDict".into());
    if !fields.iter().all(|(k, _, _)| is_valid_td_key(k))
    {
        return emit_functional_typed_dict(name, fields, ctx);
    }
    let td_sym = ctx.typing_sym("TypedDict");
    let nr_sym = ctx.typing_sym("NotRequired");
    let tp = if type_params.is_empty() { String::new() } else { format!("[{}]", type_params.join(", ")) };
    let mut lines = vec![format!("class {name}{tp}({td_sym}):")];
    if fields.is_empty() { lines.push("    pass".into()); return lines; }
    for (key, t_str, req) in fields
    {
        if !req
        {
            ctx.needed_typing.insert("NotRequired".into());
            lines.push(format!("    {key}: {nr_sym}[{t_str}]"));
        }
        else { lines.push(format!("    {key}: {t_str}")); }
    }
    lines
}

fn is_valid_td_key(key: &str) -> bool
{
    let mut chars = key.chars();
    let Some(first) = chars.next() else { return false; };
    if !(first.is_ascii_alphabetic() || first == '_') { return false; }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') { return false; }
    !is_hard_keyword(key) && key != "__annotations__"
}

/// Emit functional `Name = TypedDict('Name', {...})` lines wrapped `<= 100` chars.
pub(super) fn emit_functional_typed_dict(
    name: &str,
    fields: &[ShapeField],
    ctx: &mut TypeEmitContext<'_>,
) -> Vec<String>
{
    let td_sym = ctx.typing_sym("TypedDict");
    let nr_sym = ctx.typing_sym("NotRequired");
    let safe = safe_runtime_names(ctx);
    let entries: Vec<String> = fields.iter().map(|(key, t_str, req)|
    {
        let val_str = if ctx.is_stub { t_str.clone() } else { quote_eager_type(t_str, &safe) };
        let val = if !req
        {
            ctx.needed_typing.insert("NotRequired".into());
            format!("{nr_sym}[{val_str}]")
        }
        else { val_str };
        format!("{}: {val}", py_repr_str(key))
    }).collect();
    let name_lit = py_repr_str(name);
    let single = format!("{name} = {td_sym}({name_lit}, {{{}}})", entries.join(", "));
    if single.len() <= 100 { return vec![single]; }
    let mut lines = vec![format!("{name} = {td_sym}("), format!("    {name_lit},"), "    {".into()];
    for e in entries { lines.push(format!("        {e},")); }
    lines.push("    },".into());
    lines.push(")".into());
    lines
}

fn safe_runtime_names(ctx: &TypeEmitContext<'_>) -> BTreeSet<String>
{
    let mut safe: BTreeSet<String> = BUILTIN_RT_TYPES.iter().map(|s| (*s).to_string()).collect();
    for s in ["Literal", "Never", "Any", "Final", "Protocol", "TypedDict", "NotRequired", "ClassVar", "Self"]
    {
        safe.insert(ctx.typing_sym(s));
    }
    for s in ["Callable", "Iterable", "Iterator", "Awaitable"] { safe.insert(ctx.abc_sym(s)); }
    safe
}

fn quote_eager_type(raw: &str, safe: &BTreeSet<String>) -> String
{
    let s = raw.trim();
    if !has_unsafe_ident(s, safe) { return s.to_string(); }
    if split_top(s, '|').len() >= 2 { return py_repr_str(s); }
    let Some(open) = s.find('[') else { return py_repr_str(s); };
    if !s.ends_with(']') || !s[..open].chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return py_repr_str(s);
    }
    let base = &s[..open];
    if !safe.contains(base) { return py_repr_str(s); }
    let inner = &s[open + 1..s.len() - 1];
    if base == "Callable" || base == "_tython_Callable"
    {
        let top = split_top(inner, ',');
        if top.len() == 2
        {
            return format!("{base}[{}, {}]", quote_callable_params(top[0].trim(), safe), quote_eager_type(top[1], safe));
        }
        return py_repr_str(s);
    }
    if s == "tuple[()]" { return s.to_string(); }
    let args: Vec<String> = split_top(inner, ',').into_iter().map(|a|
    {
        let t = a.trim();
        if t == "..." { "...".into() } else { quote_eager_type(t, safe) }
    }).collect();
    format!("{base}[{}]", args.join(", "))
}

fn quote_callable_params(p: &str, safe: &BTreeSet<String>) -> String
{
    if p == "..." { return "...".into(); }
    if p.starts_with('[') && p.ends_with(']')
    {
        let inner = &p[1..p.len() - 1];
        if inner.trim().is_empty() { return "[]".into(); }
        let items: Vec<String> = split_top(inner, ',').into_iter()
            .map(|a| quote_eager_type(a, safe)).collect();
        return format!("[{}]", items.join(", "));
    }
    py_repr_str(p)
}

fn has_unsafe_ident(s: &str, safe: &BTreeSet<String>) -> bool
{
    let b = s.as_bytes();
    let (mut i, mut quote) = (0, None::<u8>);
    while i < b.len()
    {
        if let Some(q) = quote
        {
            if b[i] == b'\\' { i += 2; continue; }
            if b[i] == q { quote = None; }
            i += 1;
            continue;
        }
        if b[i] == b'\'' || b[i] == b'"' { quote = Some(b[i]); i += 1; continue; }
        if b[i].is_ascii_alphabetic() || b[i] == b'_'
        {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') { i += 1; }
            let ident = &s[start..i];
            if !safe.contains(ident) { return true; }
            continue;
        }
        i += 1;
    }
    false
}

fn split_top(s: &str, sep: char) -> Vec<&str>
{
    let (mut parts, mut start, mut depth, mut quote) = (Vec::new(), 0, 0usize, None::<char>);
    let mut esc = false;
    for (i, ch) in s.char_indices()
    {
        if let Some(q) = quote
        {
            if esc { esc = false; } else if ch == '\\' { esc = true; } else if ch == q { quote = None; }
            continue;
        }
        match ch
        {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if depth == 0 && c == sep => { parts.push(&s[start..i]); start = i + ch.len_utf8(); }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}
