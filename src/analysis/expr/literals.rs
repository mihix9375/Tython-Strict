//! Container literal checking (lists, sets, tuples, dicts) for Tython.

use crate::analysis::builtins::is_hashable;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dict_get::iter_elem_type;
use crate::analysis::expr::expected::extract_seq_expected;
use crate::analysis::expr::union_lit::{check_dict_against_union, check_typed_dict_lit, unpack_dict_entry};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::query::flatten_union;
use crate::types::subtyping::{is_assignable, narrow_none, resolve_type};
use crate::types::typesys::{make_union, FieldSpec, TType, TypedDictShape};

/// Sequence literal kind.
pub(crate) enum SeqKind { List, Set, Tuple }

fn check_seq_elem(e: &Expr, exp: Option<&TType>, ctx: &mut CheckContext) -> TType
{
    if let ExprKind::Starred(inner) = &e.kind
    {
        let it = check_expr(inner, ctx, None);
        let et = iter_elem_type(&it, inner, ctx);
        ctx.expr_types.insert(e.id, et.clone());
        return et;
    }
    check_expr(e, ctx, exp)
}

fn check_tuple_lit(elts: &[Expr], res_exp: Option<&TType>, ctx: &mut CheckContext) -> TType
{
    if !elts.iter().any(|e| matches!(e.kind, ExprKind::Starred(_)))
    {
        if let Some(TType::Tuple { elems: exp_elems, variadic: false }) = res_exp
        {
            if exp_elems.len() == elts.len()
            {
                let out = elts.iter().zip(exp_elems.iter()).map(|(e, et)| check_expr(e, ctx, Some(et))).collect();
                return TType::Tuple { elems: out, variadic: false };
            }
        }
        let el_exp = match res_exp { Some(TType::Tuple { elems, variadic: true }) => elems.first().cloned(), _ => None };
        let out = elts.iter().map(|e| check_expr(e, ctx, el_exp.as_ref())).collect();
        return TType::Tuple { elems: out, variadic: false };
    }
    let (mut out, mut variadic) = (Vec::new(), false);
    for e in elts
    {
        if let ExprKind::Starred(inner) = &e.kind
        {
            let raw = check_expr(inner, ctx, None);
            if let TType::Tuple { elems, variadic: false } = resolve_type(&raw, &ctx.type_env) { out.extend(elems); }
            else { variadic = true; out.push(iter_elem_type(&raw, inner, ctx)); }
        }
        else { out.push(check_expr(e, ctx, None)); }
    }
    if variadic { TType::Tuple { elems: vec![if out.is_empty() { TType::Never } else { make_union(out) }], variadic: true } }
    else { TType::Tuple { elems: out, variadic: false } }
}

/// Check list, set, and tuple literal expressions (`#38`, `#63`).
pub(crate) fn check_seq(kind: SeqKind, elts: &[Expr], expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let res_exp = expected.map(|e| narrow_none(&resolve_type(e, &ctx.type_env), false));
    if matches!(kind, SeqKind::Tuple) { return check_tuple_lit(elts, res_exp.as_ref(), ctx); }
    if matches!(kind, SeqKind::List) && elts.len() == 1 && matches!(elts[0].kind, ExprKind::List(_)) && res_exp.is_none()
    {
        let mut cur = &elts[0];
        let mut ids = Vec::new();
        while let ExprKind::List(inner) = &cur.kind
        {
            if inner.len() != 1 { break; }
            ids.push(cur.id);
            cur = &inner[0];
        }
        let mut t = check_expr(cur, ctx, None);
        for id in ids.into_iter().rev() { t = TType::List(Box::new(t)); ctx.expr_types.insert(id, t.clone()); }
        return TType::List(Box::new(t));
    }
    let is_list = matches!(kind, SeqKind::List);
    if elts.is_empty()
    {
        let ok = expected.is_some_and(|e|
        {
            let narrow = narrow_none(&resolve_type(e, &ctx.type_env), false);
            flatten_union(&narrow).iter().any(|m| match (is_list, resolve_type(m, &ctx.type_env))
            {
                (true, TType::List(_) | TType::Sequence(_) | TType::Iterable(_)) => true,
                (false, TType::Set(_)) => true,
                _ => false,
            })
        });
        if !ok { ctx.expr_error(expr, "TY201", format!("Empty {} literal requires a type annotation", if is_list { "list" } else { "set" })); }
        return if is_list { TType::List(Box::new(TType::Never)) } else { TType::Set(Box::new(TType::Never)) };
    }
    let elem_exp = extract_seq_expected(expected, is_list, !is_list, &ctx.type_env);
    let mut elt_types = Vec::with_capacity(elts.len());
    for e in elts
    {
        let et = check_seq_elem(e, elem_exp.as_ref(), ctx);
        if !is_list && !matches!(et, TType::Never)
        {
            if !is_hashable(&et, &ctx.type_env) { ctx.expr_error(e, "TY204", format!("Unhashable set element type '{}'", format_type(&et))); }
            crate::analysis::effects::invalidate_nested_dunders(&et, &["__hash__", "__eq__"], ctx);
        }
        elt_types.push(et);
    }
    if let Some(ref ee) = elem_exp
    {
        if elt_types.iter().all(|et| is_assignable(et, ee, &ctx.type_env))
        {
            return if is_list { TType::List(Box::new(ee.clone())) } else { TType::Set(Box::new(ee.clone())) };
        }
    }
    let u = make_union(elt_types);
    if is_list { TType::List(Box::new(u)) } else { TType::Set(Box::new(u)) }
}

fn collect_dict_entries(entries: &[(Option<Expr>, Expr)], dk: Option<&TType>, dv: Option<&TType>, ctx: &mut CheckContext) -> (Vec<TType>, Vec<TType>)
{
    let (mut kt, mut vt) = (Vec::new(), Vec::new());
    for (k_opt, v) in entries
    {
        if let Some(ke) = k_opt
        {
            let k = check_expr(ke, ctx, dk);
            if !matches!(k, TType::Never)
            {
                if !is_hashable(&k, &ctx.type_env) { ctx.expr_error(ke, "TY204", format!("Unhashable dict key type '{}'", format_type(&k))); }
                crate::analysis::effects::invalidate_nested_dunders(&k, &["__hash__", "__eq__"], ctx);
            }
            kt.push(k);
            vt.push(check_expr(v, ctx, dv));
        }
        else { let (sk, sv) = unpack_dict_entry(v, ctx); kt.push(sk); vt.push(sv); }
    }
    (kt, vt)
}

/// Check dict literals against `Dict`, `Mapping`, `TypedDictShape`, or infer structural shape (`#38`, `#63`).
pub(crate) fn check_dict_lit(entries: &[(Option<Expr>, Expr)], expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let res_exp = expected.map(|e| narrow_none(&resolve_type(e, &ctx.type_env), false));
    match &res_exp
    {
        Some(TType::TypedDict(shape)) => return check_typed_dict_lit(entries, shape, expr, ctx),
        Some(TType::Dict(dk, dv)) => return check_homogeneous_dict_lit(entries, dk, dv, ctx),
        Some(TType::Mapping(kv)) => return check_homogeneous_dict_lit(entries, &kv.0, &kv.1, ctx),
        Some(TType::Union(ms)) =>
        {
            if let Some(matched) = check_dict_against_union(
                ms, ctx,
                |shape, c| check_typed_dict_lit(entries, shape, expr, c),
                |dk, dv, c| check_homogeneous_dict_lit(entries, dk, dv, c),
            )
            {
                return matched;
            }
            if entries.is_empty() && ms.iter().any(|m| matches!(resolve_type(m, &ctx.type_env), TType::Mapping(_)))
            {
                return TType::Dict(Box::new(TType::Never), Box::new(TType::Never));
            }
        }
        _ => {}
    }
    if entries.is_empty()
    {
        ctx.expr_error(expr, "TY201", "Empty dict literal requires a type annotation");
        return TType::Dict(Box::new(TType::Never), Box::new(TType::Never));
    }
    if entries.iter().all(|(k, _)| matches!(k, Some(Expr { kind: ExprKind::Str(_), .. })))
    {
        let mut fields = Vec::with_capacity(entries.len());
        for (k_opt, v) in entries
        {
            let Some(k) = k_opt else { continue; };
            let ExprKind::Str(key_s) = &k.kind else { continue; };
            ctx.expr_types.insert(k.id, TType::str());
            fields.push(FieldSpec::new(key_s.clone(), check_expr(v, ctx, None), true, false));
        }
        return TType::TypedDict(TypedDictShape { name: None, fields });
    }
    let (kts, vts) = collect_dict_entries(entries, None, None, ctx);
    TType::Dict(Box::new(make_union(kts)), Box::new(make_union(vts)))
}

fn check_homogeneous_dict_lit(entries: &[(Option<Expr>, Expr)], dk: &TType, dv: &TType, ctx: &mut CheckContext) -> TType
{
    if entries.is_empty() { return TType::Dict(Box::new(TType::Never), Box::new(TType::Never)); }
    let (kt, vt) = collect_dict_entries(entries, Some(dk), Some(dv), ctx);
    if kt.iter().all(|k| is_assignable(k, dk, &ctx.type_env)) && vt.iter().all(|v| is_assignable(v, dv, &ctx.type_env))
    {
        return TType::Dict(Box::new(dk.clone()), Box::new(dv.clone()));
    }
    TType::Dict(Box::new(make_union(kt)), Box::new(make_union(vt)))
}
