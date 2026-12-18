//! Line-wrapping helper for long runtime `@boundary` spec expressions.

fn split_top_commas(text: &str) -> Vec<String>
{
    let mut parts = Vec::new();
    let mut depth: usize = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;
    for (idx, ch) in text.char_indices()
    {
        if let Some(q) = quote
        {
            if escaped { escaped = false; }
            else if ch == '\\' { escaped = true; }
            else if ch == q { quote = None; }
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
    let mut depth: usize = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in text.char_indices()
    {
        if let Some(q) = quote
        {
            if escaped { escaped = false; }
            else if ch == '\\' { escaped = true; }
            else if ch == q { quote = None; }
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

/// Wrap long tuple/dict runtime spec expressions so every line stays <= 100 chars.
pub fn wrap_spec(spec: &str, indent: &str, trailing: &str) -> Vec<String>
{
    wrap_spec_budget(spec, indent, 0, trailing)
}

fn wrap_spec_budget(spec: &str, indent: &str, prefix_len: usize, trailing: &str) -> Vec<String>
{
    if indent.len() + prefix_len + spec.len() + trailing.len() <= 100
    {
        return vec![format!("{indent}{spec}{trailing}")];
    }
    for (open_ch, close_ch) in [('(', ')'), ('{', '}')]
    {
        if spec.starts_with(open_ch) && spec.ends_with(close_ch)
        {
            let items = split_top_commas(&spec[1..spec.len() - 1]);
            if items.len() >= 2 || (items.len() == 1 && indent.len() + prefix_len + spec.len() > 100)
            {
                let mut out = vec![format!("{indent}{open_ch}")];
                let inner_indent = format!("{indent}    ");
                for item in items { out.extend(wrap_spec_budget(&item, &inner_indent, 0, ",")); }
                out.push(format!("{indent}{close_ch}{trailing}"));
                return out;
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
