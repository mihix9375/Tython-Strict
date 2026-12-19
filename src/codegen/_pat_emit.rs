//! Pattern emission for Python 3.12+ `match` / `case` clauses.

use crate::codegen::expr_emit::emit_expr;
use crate::syntax::ast::{ExprKind, Pattern, PatternKind, SingletonVal};

/// Render a `Pattern` AST node into a Python 3.12 `case` pattern string.
pub fn emit_pattern(pat: &Pattern) -> String
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern, name } => match (pattern, name)
        {
            (None, None) => "_".to_string(),
            (None, Some(n)) => n.clone(),
            (Some(p), Some(n)) =>
            {
                let inner = emit_pattern(p);
                if matches!(&p.kind, PatternKind::MatchOr(_) | PatternKind::MatchAs { pattern: Some(_), .. })
                {
                    format!("({inner}) as {n}")
                }
                else { format!("{inner} as {n}") }
            }
            (Some(p), None) => emit_pattern(p),
        },
        PatternKind::MatchSingleton(val) => match val
        {
            SingletonVal::None => "None".to_string(),
            SingletonVal::Bool(true) => "True".to_string(),
            SingletonVal::Bool(false) => "False".to_string(),
        },
        PatternKind::MatchValue(expr) => emit_expr(expr),
        PatternKind::MatchOr(pats) =>
        {
            let parts: Vec<String> = pats.iter().map(|p|
            {
                let s = emit_pattern(p);
                if matches!(&p.kind, PatternKind::MatchAs { pattern: Some(_), name: Some(_) })
                {
                    format!("({s})")
                }
                else { s }
            }).collect();
            parts.join(" | ")
        }
        PatternKind::MatchSequence(pats) =>
        {
            let parts: Vec<String> = pats.iter().map(emit_pattern).collect();
            format!("[{}]", parts.join(", "))
        }
        PatternKind::MatchMapping { keys, patterns, rest } =>
        {
            let mut entries: Vec<String> = keys
                .iter()
                .zip(patterns.iter())
                .map(|(k, p)| format!("{}: {}", emit_expr(k), emit_pattern(p)))
                .collect();
            if let Some(r) = rest { entries.push(format!("**{r}")); }
            format!("{{{}}}", entries.join(", "))
        }
        PatternKind::MatchClass { cls, patterns, kwd_attrs, kwd_patterns } =>
        {
            let mut parts: Vec<String> = patterns.iter().map(emit_pattern).collect();
            for (k, p) in kwd_attrs.iter().zip(kwd_patterns.iter())
            {
                parts.push(format!("{k}={}", emit_pattern(p)));
            }
            format!("{}({})", emit_expr(cls), parts.join(", "))
        }
        PatternKind::MatchStar(name) => match name
        {
            Some(n) => format!("*{n}"),
            None => "*_".to_string(),
        },
    }
}

fn is_class_pat(p: &Pattern, name: &str) -> bool
{
    matches!(&p.kind, PatternKind::MatchClass { cls, patterns, kwd_attrs, .. }
        if patterns.len() <= 1 && kwd_attrs.is_empty() && matches!(&cls.kind, ExprKind::Name(n) if n == name))
}

fn needs_int_bool_guard(p: &Pattern) -> bool
{
    match &p.kind
    {
        PatternKind::MatchClass { .. } => is_class_pat(p, "int"),
        PatternKind::MatchAs { pattern: Some(sub), .. } => needs_int_bool_guard(sub),
        PatternKind::MatchOr(ps) =>
            ps.iter().any(needs_int_bool_guard) && !ps.iter().any(|x| is_class_pat(x, "bool")),
        _ => false,
    }
}

/// Format a `case` pattern, injecting a `not isinstance(..., bool)` guard for `int()` / `int(y)` (`#109`, `#144`).
pub(super) fn emit_case_pattern(pat: &Pattern, tmp_idx: &mut usize) -> (String, Option<String>)
{
    if !needs_int_bool_guard(pat) { return (emit_pattern(pat), None); }
    if let PatternKind::MatchAs { pattern: Some(_), name: Some(n) } = &pat.kind
    {
        return (emit_pattern(pat), Some(format!("not isinstance({n}, bool)")));
    }
    if let PatternKind::MatchClass { cls, patterns, kwd_attrs, .. } = &pat.kind
    {
        if patterns.len() == 1 && kwd_attrs.is_empty() && matches!(&cls.kind, ExprKind::Name(cn) if cn == "int")
        {
            if let PatternKind::MatchAs { pattern: None, name: Some(y) } = &patterns[0].kind
            {
                return (emit_pattern(pat), Some(format!("not isinstance({y}, bool)")));
            }
        }
    }
    let tmp = format!("_tython_m{}", *tmp_idx);
    *tmp_idx += 1;
    let inner = emit_pattern(pat);
    let wrapped = if matches!(&pat.kind, PatternKind::MatchOr(_)) { format!("({inner}) as {tmp}") } else { format!("{inner} as {tmp}") };
    (wrapped, Some(format!("not isinstance({tmp}, bool)")))
}
