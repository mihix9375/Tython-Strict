//! Pattern emission for Python 3.12+ `match` / `case` clauses.

use crate::codegen::expr_emit::emit_expr;
use crate::syntax::ast::{Pattern, PatternKind, SingletonVal};

/// Render a `Pattern` AST node into a Python 3.12 `case` pattern string.
pub fn emit_pattern(pat: &Pattern) -> String
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern, name } => match (pattern, name)
        {
            (None, None) => "_".to_string(),
            (None, Some(n)) => n.clone(),
            (Some(p), Some(n)) => format!("{} as {n}", emit_pattern(p)),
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
            let parts: Vec<String> = pats.iter().map(emit_pattern).collect();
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
