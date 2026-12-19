//! Extra dataclass validation and `dataclasses.replace()` checking (`#179`, `#181`, `#201`, `#211`, `#217`, `#219`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_init_check::collect_dataclass_info;
use crate::analysis::builtins::is_hashable;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, ParamType, TType};

/// Parse `field(default=..., default_factory=..., init=..., kw_only=..., compare=...)`.
pub(super) fn parse_dc_field(val: &Expr) -> (bool, bool, Option<bool>, bool)
{
    if let ExprKind::Call { func, keywords, .. } = &val.kind
    {
        let is_f = matches!(&func.kind, ExprKind::Name(id) if id == "field")
            || matches!(&func.kind, ExprKind::Attribute { attr, .. } if attr == "field");
        if is_f
        {
            let has_def = keywords.iter().any(|(k, _)| matches!(k.as_deref(), Some("default" | "default_factory")));
            let init = !keywords.iter().any(|(k, v)| k.as_deref() == Some("init") && matches!(&v.kind, ExprKind::Bool(false)));
            let kw_o = keywords.iter().find_map(|(k, v)|
            {
                if k.as_deref() == Some("kw_only")
                {
                    return match &v.kind { ExprKind::Bool(b) => Some(*b), _ => None };
                }
                None
            });
            let cmp = !keywords.iter().any(|(k, v)| k.as_deref() == Some("compare") && matches!(&v.kind, ExprKind::Bool(false)));
            return (has_def, init, kw_o, cmp);
        }
    }
    (true, true, None, true)
}

/// Extract string literal names from `__match_args__ = (...)`.
pub(super) fn extract_match_args(val: &Expr) -> Option<Vec<String>>
{
    let items = match &val.kind { ExprKind::Tuple(vs) | ExprKind::List(vs) => vs, _ => return None };
    items.iter().map(|it| match &it.kind { ExprKind::Str(s) => Some(s.clone()), _ => None }).collect()
}

/// Reject mixing frozen and non-frozen `@dataclass` inheritance across all ancestors (`#219`, `#244`).
pub(super) fn check_dc_frozen_inheritance(stmt: &Stmt, cls_t: &ClassType, own_frozen: bool, ctx: &mut CheckContext)
{
    for node in crate::analysis::_mro_bundle::mro_order(&TType::Class(cls_t.clone()), &ctx.type_env, false)
    {
        let TType::Class(bc) = node else { continue; };
        if !bc.is_dataclass { continue; }
        if bc.is_frozen && !own_frozen { ctx.span_error(stmt.span, "TY204", format!("Cannot inherit non-frozen dataclass '{}' from frozen dataclass '{}'", cls_t.name, bc.name)); }
        else if !bc.is_frozen && own_frozen { ctx.span_error(stmt.span, "TY204", format!("Cannot inherit frozen dataclass '{}' from non-frozen dataclass '{}'", cls_t.name, bc.name)); }
    }
}

fn unwrap_field_default<'a>(val: &'a Expr, ctx: &CheckContext) -> &'a Expr
{
    if let ExprKind::Call { func, keywords, .. } = &val.kind
    {
        let is_field = match &func.kind
        {
            ExprKind::Name(n) => ctx.is_dc_field(n) || n == "field",
            ExprKind::Attribute { value, attr } if attr == "field" =>
                matches!(&value.kind, ExprKind::Name(m) if ctx.is_dc_mod(m)),
            _ => false,
        };
        if is_field
        {
            if let Some((_, def_expr)) = keywords.iter().find(|(k, _)| k.as_deref() == Some("default"))
            {
                return def_expr;
            }
        }
    }
    val
}

fn is_mutable_dc_expr(expr: &Expr, env: &TypeEnv) -> bool
{
    let is_lit = matches!(&expr.kind,
        ExprKind::List(_) | ExprKind::Dict(_) | ExprKind::Set(_)
        | ExprKind::ListComp { .. } | ExprKind::DictComp { .. } | ExprKind::SetComp { .. })
        || matches!(&expr.kind, ExprKind::Call { func, .. }
            if matches!(&func.kind, ExprKind::Name(n) if matches!(n.as_str(), "list" | "dict" | "set")));
    if is_lit { return true; }
    if let ExprKind::Call { func, .. } = &expr.kind
    {
        if let ExprKind::Name(n) = &func.kind
        {
            if let Some(ty @ TType::Class(c)) = env.get(n)
            {
                if c.is_dataclass && !is_hashable(ty, env) { return true; }
            }
        }
    }
    false
}

/// Reject mutable literal defaults, `field(default=[])`, and mutable dataclass instance defaults (`#201`).
pub(super) fn check_dc_mutable_defaults(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::ClassDef { body, .. } = &stmt.kind else { return; };
    for s in body
    {
        if let StmtKind::VarDecl { name, value: Some(val), .. } = &s.kind
        {
            let target = unwrap_field_default(val, ctx);
            if is_mutable_dc_expr(target, &ctx.type_env)
            {
                ctx.span_error(s.span, "TY204", format!("Mutable default for dataclass field '{name}' is not allowed; use field(default_factory=...)"));
            }
        }
    }
}

/// Validate `dataclasses.replace(obj, **changes)` field names and value types (`#217`).
pub(crate) fn check_dataclass_replace(
    call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    if args.len() != 1
    {
        for a in args { check_expr(a, ctx, None); }
        for (_, v) in keywords { check_expr(v, ctx, None); }
        ctx.expr_error(call, "TY204", "dataclasses.replace() takes exactly 1 positional argument");
        return TType::Unknown;
    }
    let obj_t = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
    let TType::Class(cls) = &obj_t else
    {
        for (_, v) in keywords { check_expr(v, ctx, None); }
        ctx.expr_error(&args[0], "TY204", format!("replace() requires a dataclass instance, got '{}'", format_type(&obj_t)));
        return obj_t;
    };
    if !cls.is_dataclass
    {
        for (_, v) in keywords { check_expr(v, ctx, None); }
        ctx.expr_error(&args[0], "TY204", format!("replace() requires a dataclass instance, got '{}'", cls.name));
        return obj_t;
    }
    let (params, _) = collect_dataclass_info(cls, &ctx.type_env);
    let field_map: HashMap<&str, &ParamType> = params.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut provided = std::collections::HashSet::new();
    for (kw_name, kw_val) in keywords
    {
        let Some(k) = kw_name.as_deref() else { check_expr(kw_val, ctx, None); continue; };
        provided.insert(k);
        let Some(spec) = field_map.get(k) else { check_expr(kw_val, ctx, None); ctx.expr_error(kw_val, "TY204", format!("Dataclass '{}' has no init field '{k}'", cls.name)); continue; };
        let vt = check_expr(kw_val, ctx, Some(&spec.ty));
        if !is_assignable(&vt, &spec.ty, &ctx.type_env) { ctx.expr_error(kw_val, "TY204", format!("replace() field '{k}' expects '{}', got '{}'", format_type(&spec.ty), format_type(&vt))); }
    }
    let mut seen_iv = HashMap::new();
    for node in crate::analysis::_mro_bundle::mro_order(&obj_t, &ctx.type_env, true)
    {
        if let TType::Class(mc) = node { for f in &mc.attrs { if f.dc_init_only { seen_iv.insert(f.name.clone(), f.required && !f.has_default); } } }
    }
    for (iv, req) in seen_iv { if req && !provided.contains(iv.as_str()) { ctx.expr_error(call, "TY204", format!("InitVar '{iv}' must be specified with replace()")); } }
    obj_t
}

/// Collect compared dataclass field types (excluding `compare=False` and `InitVar`) for `#181`.
pub(crate) fn collect_compared_dc_fields(cls: &ClassType, env: &TypeEnv, seen: &mut BTreeSet<String>, out: &mut Vec<TType>)
{
    if !seen.insert(cls.name.clone()) { return; }
    if !cls.base_types.is_empty()
    {
        for bt in &cls.base_types
        {
            if let TType::Class(bc) = resolve_type(bt, env) { collect_compared_dc_fields(&bc, env, seen, out); }
        }
    }
    else
    {
        for bn in &cls.bases
        {
            if let TType::Class(bc) = resolve_type(&TType::TypeRef(bn.clone()), env) { collect_compared_dc_fields(&bc, env, seen, out); }
        }
    }
    for f in &cls.attrs
    {
        if f.dc_compare && !f.dc_init_only { out.push(f.ty.clone()); }
    }
}
