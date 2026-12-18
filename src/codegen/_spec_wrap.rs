//! Line-wrapping helper for long runtime `@boundary` spec expressions.

fn split_top_commas(text: &str) -> Vec<String>
{
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut escaped, mut start) = (0usize, None::<char>, false, 0);
    for (idx, ch) in text.char_indices()
    {
        if let Some(q) = quote
        {
            if escaped { escaped = false; } else if ch == '\\' { escaped = true; } else if ch == q { quote = None; }
            continue;
        }
        match ch
        {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 =>
            {
                let part = text[start..idx].trim();
                if !part.is_empty() { parts.push(part.to_string()); }
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() { parts.push(tail.to_string()); }
    parts
}

fn find_top_colon(text: &str) -> Option<usize>
{
    let (mut depth, mut quote, mut escaped) = (0usize, None::<char>, false);
    for (idx, ch) in text.char_indices()
    {
        if let Some(q) = quote
        {
            if escaped { escaped = false; } else if ch == '\\' { escaped = true; } else if ch == q { quote = None; }
            continue;
        }
        match ch
        {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

fn wraps_whole(text: &str, open_idx: usize) -> bool
{
    let (mut depth, mut quote, mut escaped) = (0usize, None::<char>, false);
    for (idx, ch) in text[open_idx..].char_indices()
    {
        if let Some(q) = quote
        {
            if escaped { escaped = false; } else if ch == '\\' { escaped = true; } else if ch == q { quote = None; }
            continue;
        }
        match ch
        {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' =>
            {
                depth = depth.saturating_sub(1);
                if depth == 0 { return open_idx + idx + ch.len_utf8() == text.len(); }
            }
            _ => {}
        }
    }
    false
}

/// Wrap long tuple/dict/bracket runtime spec expressions so every line stays <= 100 chars.
pub fn wrap_spec(spec: &str, indent: &str, trailing: &str) -> Vec<String>
{
    wrap_spec_budget(spec, indent, 0, trailing)
}

/// Wrap a `return <spec>` body line for a `_tython_spec_<Alias>` thunk so every line <= 100 chars.
pub(super) fn wrap_return_spec(spec: &str, indent: &str) -> Vec<String>
{
    let mut lines = wrap_spec_budget(spec, indent, "return ".len(), "");
    if let Some(first) = lines.first_mut()
    {
        *first = format!("{indent}return {}", first.trim_start());
    }
    lines
}

fn wrap_spec_budget(spec: &str, indent: &str, prefix_len: usize, trailing: &str) -> Vec<String>
{
    if indent.len() + prefix_len + spec.len() + trailing.len() <= 100
    {
        return vec![format!("{indent}{spec}{trailing}")];
    }
    for (open_ch, close_ch) in [('(', ')'), ('{', '}'), ('[', ']')]
    {
        if spec.starts_with(open_ch) && spec.ends_with(close_ch) && wraps_whole(spec, 0)
        {
            let items = split_top_commas(&spec[1..spec.len() - 1]);
            if items.len() >= 2 || (items.len() == 1 && indent.len() + prefix_len + spec.len() > 100)
            {
                return emit_wrapped(&open_ch.to_string(), &close_ch.to_string(), items, indent, trailing);
            }
        }
    }
    if spec != "tuple[()]" && spec.ends_with(']')
    {
        if let Some(open_pos) = spec.find('[')
        {
            let pfx = &spec[..open_pos];
            if !pfx.is_empty()
                && pfx.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && wraps_whole(spec, open_pos)
            {
                let items = split_top_commas(&spec[open_pos + 1..spec.len() - 1]);
                if items.len() >= 2 || (items.len() == 1 && indent.len() + prefix_len + spec.len() > 100)
                {
                    return emit_wrapped(&format!("{pfx}["), "]", items, indent, trailing);
                }
            }
        }
    }
    if prefix_len == 0
    {
        if let Some(colon) = find_top_colon(spec)
        {
            let lhs = spec[..colon].trim_end();
            let rhs = spec[colon + 1..].trim_start();
            let mut wrapped = wrap_spec_budget(rhs, indent, lhs.len() + 2, trailing);
            if let Some(first) = wrapped.first_mut()
            {
                *first = format!("{indent}{lhs}: {}", first.trim_start());
                return wrapped;
            }
        }
    }
    vec![format!("{indent}{spec}{trailing}")]
}

fn emit_wrapped(open_tok: &str, close_tok: &str, items: Vec<String>, indent: &str, trailing: &str) -> Vec<String>
{
    let mut out = vec![format!("{indent}{open_tok}")];
    let inner_indent = format!("{indent}    ");
    for item in items { out.extend(wrap_spec_budget(&item, &inner_indent, 0, ",")); }
    out.push(format!("{indent}{close_tok}{trailing}"));
    out
}
