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

fn has_unguarded_int_or(p: &Pattern) -> bool
{
    is_class_pat(p, "int")
        || matches!(&p.kind, PatternKind::MatchOr(ps)
            if ps.iter().any(|x| is_class_pat(x, "int")) && !ps.iter().any(|x| is_class_pat(x, "bool")))
}

fn push_unique_guard(guards: &mut Vec<String>, g: String)
{
    if !guards.contains(&g) { guards.push(g); }
}

fn emit_pat_guarded(pat: &Pattern, tmp_idx: &mut usize, guards: &mut Vec<String>, allow_anon: bool) -> String
{
    match &pat.kind
    {
        PatternKind::MatchClass { cls, patterns, kwd_attrs, kwd_patterns } =>
        {
            let pos_s: Vec<String> = patterns.iter().map(|p| emit_pat_guarded(p, tmp_idx, guards, allow_anon)).collect();
            let mut parts = pos_s;
            for (k, p) in kwd_attrs.iter().zip(kwd_patterns.iter()) { parts.push(format!("{k}={}", emit_pat_guarded(p, tmp_idx, guards, allow_anon))); }
            let rendered = format!("{}({})", emit_expr(cls), parts.join(", "));
            if is_class_pat(pat, "int")
            {
                if let Some(Pattern { kind: PatternKind::MatchAs { pattern: None, name: Some(y) }, .. }) = patterns.first()
                {
                    push_unique_guard(guards, format!("not isinstance({y}, bool)"));
                    return rendered;
                }
                if allow_anon
                {
                    let tmp = format!("_tython_m{}", *tmp_idx);
                    *tmp_idx += 1;
                    push_unique_guard(guards, format!("not isinstance({tmp}, bool)"));
                    return format!("{rendered} as {tmp}");
                }
            }
            rendered
        }
        PatternKind::MatchAs { pattern: Some(sub), name: Some(n) } =>
        {
            let before = guards.len();
            let inner = emit_pat_guarded(sub, tmp_idx, guards, false);
            if has_unguarded_int_or(sub) && guards.len() == before { push_unique_guard(guards, format!("not isinstance({n}, bool)")); }
            if matches!(&sub.kind, PatternKind::MatchOr(_) | PatternKind::MatchAs { pattern: Some(_), .. })
            { format!("({inner}) as {n}") } else { format!("{inner} as {n}") }
        }
        PatternKind::MatchAs { pattern: Some(sub), name: None } => emit_pat_guarded(sub, tmp_idx, guards, allow_anon),
        PatternKind::MatchSequence(pats) => format!("[{}]", pats.iter().map(|p| emit_pat_guarded(p, tmp_idx, guards, allow_anon)).collect::<Vec<_>>().join(", ")),
        PatternKind::MatchMapping { keys, patterns, rest } =>
        {
            let mut entries: Vec<String> = keys.iter().zip(patterns.iter()).map(|(k, p)| format!("{}: {}", emit_expr(k), emit_pat_guarded(p, tmp_idx, guards, allow_anon))).collect();
            if let Some(r) = rest { entries.push(format!("**{r}")); }
            format!("{{{}}}", entries.join(", "))
        }
        PatternKind::MatchOr(ps) =>
        {
            if ps.iter().any(|x| is_class_pat(x, "bool")) { return emit_pattern(pat); }
            let mut branch_guards = Vec::new();
            let parts: Vec<String> = ps.iter().map(|p|
            {
                let s = emit_pat_guarded(p, tmp_idx, &mut branch_guards, false);
                if matches!(&p.kind, PatternKind::MatchAs { pattern: Some(_), name: Some(_) }) { format!("({s})") } else { s }
            }).collect();
            let inner = parts.join(" | ");
            let has_top_int = ps.iter().any(|x| is_class_pat(x, "int"));
            for g in &branch_guards { push_unique_guard(guards, g.clone()); }
            if has_top_int && branch_guards.is_empty() && allow_anon
            {
                let tmp = format!("_tython_m{}", *tmp_idx);
                *tmp_idx += 1;
                push_unique_guard(guards, format!("not isinstance({tmp}, bool)"));
                return format!("({inner}) as {tmp}");
            }
            inner
        }
        _ => emit_pattern(pat),
    }
}

/// Format a `case` pattern, injecting `not isinstance(..., bool)` guards for top-level or nested `int(...)` (`#109`, `#144`, `#208`).
pub(super) fn emit_case_pattern(pat: &Pattern, tmp_idx: &mut usize) -> (String, Option<String>)
{
    let mut guards = Vec::new();
    let rendered = emit_pat_guarded(pat, tmp_idx, &mut guards, true);
    let guard = if guards.is_empty() { None } else { Some(guards.join(" and ")) };
    (rendered, guard)
}
