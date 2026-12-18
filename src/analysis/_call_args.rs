//! Argument-to-parameter matching (`ParamKind`, `*args`/`**kwargs`, unpacking) and `map`/`filter`.

use std::collections::{HashMap, HashSet};

use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::builtins::strip_self;
use crate::analysis::call_check::{check_typed_val, unify_tv};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{collect_class_members, substitute_type_vars};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{FuncType, ParamKind, TType};

/// Check `args` and `keywords` against `fn_t`, returning the instantiated (or `Awaitable`) return type.
pub(crate) fn check_func_args(
    fn_t: &FuncType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    let wrap = |r: TType| if fn_t.is_async { TType::Awaitable(Box::new(r)) } else { r };
    if fn_t.params.len() == 1 && fn_t.params[0].name == "*args" && matches!(fn_t.params[0].ty, TType::Unknown)
    {
        for a in args { match &a.kind { ExprKind::Starred(i) => check_expr(i, ctx, None), _ => check_expr(a, ctx, None) }; }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        return wrap((*fn_t.ret).clone());
    }
    let (mut pos_slots, mut kw_map, mut pos_only) = (Vec::new(), HashMap::new(), HashSet::new());
    let (mut va_idx, mut kw_idx) = (None, None);
    for (i, p) in fn_t.params.iter().enumerate()
    {
        match p.kind
        {
            ParamKind::PosOnly => { pos_slots.push(i); pos_only.insert(p.name.as_str()); }
            ParamKind::PosOrKw => { pos_slots.push(i); kw_map.insert(p.name.as_str(), i); }
            ParamKind::KwOnly => { kw_map.insert(p.name.as_str(), i); }
            ParamKind::VarArgs => va_idx = Some(i),
            ParamKind::KwArgs => kw_idx = Some(i),
        }
    }

    let (mut map, has_tv) = (HashMap::new(), !fn_t.type_params.is_empty());
    let (mut bound, mut pos_cur, mut unpacked_pos) = (HashSet::new(), 0usize, false);
    for arg in args
    {
        if let ExprKind::Starred(inner) = &arg.kind
        {
            let it = resolve_type(&check_expr(inner, ctx, None), &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &it
            {
                for et in elems
                {
                    if let Some(&idx) = pos_slots.get(pos_cur) { pos_cur += 1; bound.insert(idx); check_typed_val(inner, et, &fn_t.params[idx].ty, ctx, &mut map, has_tv); }
                    else if let Some(va) = va_idx { bound.insert(va); check_typed_val(inner, et, &fn_t.params[va].ty, ctx, &mut map, has_tv); }
                    else { ctx.expr_error(arg, "TY204", "Too many positional arguments"); }
                }
                continue;
            }
            unpacked_pos = true;
            if matches!(it, TType::Never) { continue; }
            let elem_t = iter_elem_type(&it, inner, ctx);
            if pos_cur >= pos_slots.len() && va_idx.is_none() { ctx.expr_error(arg, "TY204", "Too many positional arguments"); }
            else if let Some(va) = va_idx { bound.insert(va); check_typed_val(inner, &elem_t, &fn_t.params[va].ty, ctx, &mut map, has_tv); }
            else if let Some(&idx) = pos_slots.get(pos_cur) { check_typed_val(inner, &elem_t, &fn_t.params[idx].ty, ctx, &mut map, has_tv); }
            continue;
        }
        if !unpacked_pos && pos_cur < pos_slots.len()
        {
            let idx = pos_slots[pos_cur]; pos_cur += 1; bound.insert(idx);
            check_single_arg(arg, &fn_t.params[idx].ty, ctx, &mut map, has_tv);
        }
        else if let Some(va) = va_idx { bound.insert(va); check_single_arg(arg, &fn_t.params[va].ty, ctx, &mut map, has_tv); }
        else { check_expr(arg, ctx, None); ctx.expr_error(arg, "TY204", format!("Expected at most {} positional args", pos_slots.len())); }
    }

    let mut unpacked_kw = false;
    for (kw_name, kw_val) in keywords
    {
        let Some(k) = kw_name.as_deref() else { unpacked_kw = true; check_kw_unpack(kw_val, fn_t, &kw_map, kw_idx, &mut bound, &mut map, has_tv, ctx); continue; };
        if pos_only.contains(k) { if let Some(pi) = fn_t.params.iter().position(|p| p.name == k) { bound.insert(pi); } check_expr(kw_val, ctx, None); ctx.expr_error(kw_val, "TY204", format!("Positional-only parameter '{k}' cannot be passed as keyword")); continue; }
        if let Some(&idx) = kw_map.get(k)
        {
            if !bound.insert(idx) { ctx.expr_error(kw_val, "TY204", format!("Multiple values for argument '{k}'")); }
            check_single_arg(kw_val, &fn_t.params[idx].ty, ctx, &mut map, has_tv);
        }
        else if let Some(kwi) = kw_idx { bound.insert(kwi); check_single_arg(kw_val, &fn_t.params[kwi].ty, ctx, &mut map, has_tv); }
        else { check_expr(kw_val, ctx, None); ctx.expr_error(kw_val, "TY204", format!("Unexpected keyword argument '{k}'")); }
    }

    for (idx, p) in fn_t.params.iter().enumerate()
    {
        if bound.contains(&idx) || p.has_default || matches!(p.kind, ParamKind::VarArgs | ParamKind::KwArgs) { continue; }
        if (unpacked_pos && matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)) || (unpacked_kw && matches!(p.kind, ParamKind::PosOrKw | ParamKind::KwOnly)) { continue; }
        ctx.expr_error(call, "TY204", format!("Missing required argument '{}'", p.name));
    }
    let ret = if map.is_empty() { (*fn_t.ret).clone() } else { substitute_type_vars(&fn_t.ret, &map) };
    wrap(ret)
}

#[allow(clippy::too_many_arguments)]
fn check_kw_unpack(
    kw_val: &Expr, fn_t: &FuncType, kw_map: &HashMap<&str, usize>, kw_idx: Option<usize>,
    bound: &mut HashSet<usize>, map: &mut HashMap<String, TType>, has_tv: bool, ctx: &mut CheckContext,
)
{
    let dt = resolve_type(&check_expr(kw_val, ctx, None), &ctx.type_env);
    match &dt
    {
        TType::Never => {}
        TType::Unknown => { ctx.expr_error(kw_val, "TY205", "Cannot unpack 'unknown' into keyword arguments"); }
        TType::Dict(dk, dv) =>
        {
            if !is_assignable(dk, &TType::str(), &ctx.type_env) { ctx.expr_error(kw_val, "TY204", "**kwargs keys must be str"); }
            if let Some(kwi) = kw_idx { check_typed_val(kw_val, dv, &fn_t.params[kwi].ty, ctx, map, has_tv); }
        }
        TType::TypedDict(shape) => for f in &shape.fields
        {
            if let Some(&idx) = kw_map.get(f.name.as_str())
            {
                if !bound.insert(idx) { ctx.expr_error(kw_val, "TY204", format!("Multiple values for '{}'", f.name)); }
                check_typed_val(kw_val, &f.ty, &fn_t.params[idx].ty, ctx, map, has_tv);
            }
            else if let Some(kwi) = kw_idx { check_typed_val(kw_val, &f.ty, &fn_t.params[kwi].ty, ctx, map, has_tv); }
            else { ctx.expr_error(kw_val, "TY204", format!("Unexpected keyword '{}' in **kwargs", f.name)); }
        },
        _ => { ctx.expr_error(kw_val, "TY204", format!("**kwargs requires dict, got '{}'", format_type(&dt))); }
    }
}

fn check_single_arg(arg: &Expr, param_t: &TType, ctx: &mut CheckContext, map: &mut HashMap<String, TType>, infer_tv: bool)
{
    let exp = if map.is_empty() { param_t.clone() } else { substitute_type_vars(param_t, map) };
    let arg_t = check_expr(arg, ctx, Some(&exp));
    check_typed_val(arg, &arg_t, param_t, ctx, map, infer_tv);
}

pub(crate) fn check_map_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() < 2 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "map() requires a callable and iterable(s)"); return TType::Iterator(Box::new(TType::Unknown)); }
    let fn_t = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
    let elems: Vec<TType> = args[1..].iter().map(|a| { let t = resolve_type(&check_expr(a, ctx, None), &ctx.type_env); if matches!(t, TType::Never) { TType::Never } else { iter_elem_type(&t, a, ctx) } }).collect();
    let callable = match fn_t
    {
        TType::Never => return TType::Iterator(Box::new(TType::Never)),
        TType::Unknown => { ctx.expr_error(&args[0], "TY205", "Cannot pass 'unknown' callable to map()"); return TType::Iterator(Box::new(TType::Unknown)); }
        TType::Func(f) => f,
        TType::Type(inner) => match resolve_type(&inner, &ctx.type_env)
        {
            TType::Class(c) =>
            {
                let ps = collect_class_members(&TType::Class(c.clone()), &ctx.type_env).1.get("__init__").map(|m| strip_self(m).params).unwrap_or_default();
                FuncType { params: ps, ret: Box::new(TType::Class(c.clone())), type_params: c.type_params, is_async: false }
            }
            _ => { ctx.expr_error(&args[0], "TY204", "map() first argument must be callable"); return TType::Iterator(Box::new(TType::Unknown)); }
        },
        _ => { ctx.expr_error(&args[0], "TY204", "map() first argument must be callable"); return TType::Iterator(Box::new(TType::Unknown)); }
    };
    let mut map = HashMap::new();
    for (i, et) in elems.iter().enumerate()
    {
        if let Some(pt) = callable.params.get(i)
        {
            if !callable.type_params.is_empty() { unify_tv(&pt.ty, et, &mut map, &ctx.type_env); }
            let exp = substitute_type_vars(&pt.ty, &map);
            if !is_assignable(et, &exp, &ctx.type_env) { ctx.expr_error(&args[i + 1], "TY204", format!("map() arg '{}' incompatible with '{}'", format_type(et), format_type(&exp))); }
        }
    }
    TType::Iterator(Box::new(substitute_type_vars(&callable.ret, &map)))
}

pub(crate) fn check_filter_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 2 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "filter() takes 2 positional arguments"); return TType::Iterator(Box::new(TType::Unknown)); }
    let t1 = resolve_type(&check_expr(&args[1], ctx, None), &ctx.type_env);
    let elem = if matches!(t1, TType::Never) { TType::Never } else { iter_elem_type(&t1, &args[1], ctx) };
    if !matches!(&args[0].kind, ExprKind::NoneLit)
    {
        let ft = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
        if matches!(ft, TType::Unknown) { ctx.expr_error(&args[0], "TY205", "Cannot pass 'unknown' callable to filter()"); }
        else if let TType::Func(f) = &ft { if let Some(p0) = f.params.first() { if !is_assignable(&elem, &p0.ty, &ctx.type_env) { ctx.expr_error(&args[0], "TY204", "filter() predicate incompatible with element"); } } }
        else if !matches!(ft, TType::Never | TType::Type(_)) { ctx.expr_error(&args[0], "TY204", "filter() first arg must be callable or None"); }
    }
    TType::Iterator(Box::new(elem))
}
