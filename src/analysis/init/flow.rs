//! Helper routines for `__init__` target extraction and `@dataclass` `__post_init__` checking (`#147`, `#153`, `#155`, `#185`).

use std::collections::{HashMap, HashSet};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::init::{analyze_block, InitCtx};
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::typesys::ClassType;

/// Extract all `self.<attr>` names assigned by a simple, tuple/list unpacking, or starred target (`#155`).
pub(super) fn collect_self_assigned(target: &Expr, self_name: &str, out: &mut HashSet<String>)
{
    match &target.kind
    {
        ExprKind::Attribute { value, attr } =>
        {
            if matches!(&value.kind, ExprKind::Name(n) if n == self_name) { out.insert(attr.clone()); }
        }
        ExprKind::Tuple(elts) | ExprKind::List(elts) => for e in elts { collect_self_assigned(e, self_name, out); },
        ExprKind::Starred(inner) => collect_self_assigned(inner, self_name, out),
        _ => {}
    }
}

/// Intersect two optional sets (used for `early_ret` and `break_assigned`).
pub(super) fn merge_opt_set(a: Option<HashSet<String>>, b: Option<HashSet<String>>) -> Option<HashSet<String>>
{
    match (a, b)
    {
        (Some(x), Some(y)) => Some(x.intersection(&y).cloned().collect()),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// Check `field(init=False)` fields without default are initialized in `__post_init__` (`#185`).
pub(super) fn check_dc_post_init(stmt: &Stmt, cls: &ClassType, ctx: &mut CheckContext)
{
    let StmtKind::ClassDef { methods, .. } = &stmt.kind else { return; };
    let req: Vec<&str> = cls.attrs.iter().filter(|f| !f.dc_init && !f.dc_init_only && f.required && !f.has_default).map(|f| f.name.as_str()).collect();
    if req.is_empty() { return; }
    let Some(pi) = methods.iter().find(|m| matches!(&m.kind, StmtKind::FuncDef { name, .. } if name == "__post_init__")) else
    {
        ctx.span_error(stmt.span, "TY204", format!("Dataclass '{}' has init=False field(s) ({}) without '__post_init__'", cls.name, req.join(", ")));
        return;
    };
    let StmtKind::FuncDef { params, body, .. } = &pi.kind else { return; };
    let self_name = params.first().map_or("self", |p| p.name.as_str());
    let mut ic = InitCtx::from_ctx(ctx);
    let mut nested = HashMap::new();
    let state = analyze_block(body, self_name, &cls.name, &HashSet::new(), false, &req, &[], &mut nested, &mut ic);
    ctx.diagnostics.extend(ic.diags);
    let final_set = match (state.reaches_end, state.early_ret)
    {
        (true, Some(er)) => state.assigned.intersection(&er).cloned().collect(),
        (true, None) => state.assigned, (false, Some(er)) => er, (false, None) => return,
    };
    for f in &req
    {
        if !final_set.contains(*f) { ctx.span_error(pi.span, "TY204", format!("Dataclass '{}' '__post_init__' does not initialize field '{f}' on all paths", cls.name)); }
    }
}
