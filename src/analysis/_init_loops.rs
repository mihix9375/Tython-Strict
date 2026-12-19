//! Helper routines for `__init__` target extraction and loop analysis (`#147`, `#153`, `#155`, `#157`).

use std::collections::HashSet;

use crate::syntax::ast::{Expr, ExprKind};

/// Extract all `self.<attr>` names assigned by a simple, tuple/list unpacking, or starred target (`#155`).
pub(super) fn collect_self_assigned(target: &Expr, self_name: &str, out: &mut HashSet<String>)
{
    match &target.kind
    {
        ExprKind::Attribute { value, attr } =>
        {
            if matches!(&value.kind, ExprKind::Name(n) if n == self_name)
            {
                out.insert(attr.clone());
            }
        }
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            for e in elts { collect_self_assigned(e, self_name, out); }
        }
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

fn collect_dc_rec(ty: &crate::types::typesys::TType, env: &crate::types::subtyping::TypeEnv, seen: &mut std::collections::BTreeSet<String>, fields: &mut Vec<crate::types::typesys::FieldSpec>, frozen: &mut bool)
{
    let res = match ty { crate::types::typesys::TType::TypeRef(_) | crate::types::typesys::TType::GenericRef(_) => crate::types::subtyping::resolve_type(ty, env), _ => ty.clone() };
    let crate::types::typesys::TType::Class(c) = res else { return; };
    if !seen.insert(c.name.clone()) { return; }
    if c.is_frozen { *frozen = true; }
    if !c.base_types.is_empty() { for bt in &c.base_types { collect_dc_rec(bt, env, seen, fields, frozen); } }
    else { for bn in &c.bases { collect_dc_rec(&crate::types::typesys::TType::TypeRef(bn.clone()), env, seen, fields, frozen); } }
    for f in &c.attrs
    {
        if let Some(pos) = fields.iter().position(|x| x.name == f.name) { fields[pos] = f.clone(); }
        else { fields.push(f.clone()); }
    }
}

/// Check `field(init=False)` fields without default are initialized in `__post_init__` (`#185`).
pub(super) fn check_dc_post_init(
    stmt: &crate::syntax::ast::Stmt,
    cls: &crate::types::typesys::ClassType,
    ctx: &mut crate::analysis::check_ctx::CheckContext,
)
{
    let crate::syntax::ast::StmtKind::ClassDef { methods, .. } = &stmt.kind else { return; };
    let req: Vec<&str> = cls.attrs.iter().filter(|f| !f.dc_init && !f.dc_init_only && f.required && !f.has_default).map(|f| f.name.as_str()).collect();
    if req.is_empty() { return; }
    let Some(pi) = methods.iter().find(|m| matches!(&m.kind, crate::syntax::ast::StmtKind::FuncDef { name, .. } if name == "__post_init__")) else
    {
        ctx.span_error(stmt.span, "TY204", format!("Dataclass '{}' has init=False field(s) ({}) without '__post_init__'", cls.name, req.join(", ")));
        return;
    };
    let crate::syntax::ast::StmtKind::FuncDef { params, body, .. } = &pi.kind else { return; };
    let self_name = params.first().map_or("self", |p| p.name.as_str());
    let (exh, etypes) = (ctx.exhausted_matches.clone(), ctx.expr_types.clone());
    let mut nested = std::collections::HashMap::new();
    let state = crate::analysis::_init_check::analyze_block(body, self_name, &cls.name, &HashSet::new(), false, &req, &[], &exh, &etypes, &mut nested, ctx);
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

/// Collect inherited `@dataclass` constructor params (honoring `init=False`, `kw_only=True`) and `is_frozen`.
pub(crate) fn collect_dataclass_info(cls: &crate::types::typesys::ClassType, env: &crate::types::subtyping::TypeEnv) -> (Vec<crate::types::typesys::ParamType>, bool)
{
    let (mut seen, mut fields, mut frozen) = (std::collections::BTreeSet::new(), Vec::new(), cls.is_frozen);
    collect_dc_rec(&crate::types::typesys::TType::Class(cls.clone()), env, &mut seen, &mut fields, &mut frozen);
    let params = fields.into_iter().filter(|a| a.dc_init).map(|a|
    {
        let kind = if a.dc_kw_only == Some(true) { crate::types::typesys::ParamKind::KwOnly } else { crate::types::typesys::ParamKind::PosOrKw };
        crate::types::typesys::ParamType::with_kind(a.name, a.ty, !a.required || a.has_default, kind)
    }).collect();
    (params, frozen)
}
