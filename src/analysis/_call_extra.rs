//! Type-variable unification, `type()` call checking, and `dataclasses.field()` helpers.

use std::collections::{HashMap, HashSet};

use crate::analysis::_ops_check::widen_literal;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{FuncType, TType};

/// Unify type variables in `pat` against concrete `arg` type, locking invariant occurrences (`#83`).
pub(crate) fn unify_tv(
    pat: &TType, arg: &TType, mapping: &mut HashMap<String, TType>,
    locked: &mut HashSet<String>, in_invariant: bool, env: &TypeEnv,
)
{
    match (pat, arg)
    {
        (TType::TypeVar { name, .. }, _) =>
        {
            if locked.contains(name) && !matches!(mapping.get(name), None | Some(TType::Never)) { return; }
            let should_set = match mapping.get(name) { None | Some(TType::Never) => true, Some(prev) => is_assignable(prev, arg, env) };
            if should_set
            {
                mapping.insert(name.clone(), arg.clone());
                if in_invariant && !matches!(arg, TType::Never) { locked.insert(name.clone()); }
            }
        }
        (TType::List(pe), TType::List(ae)) | (TType::Set(pe), TType::Set(ae)) => unify_tv(pe, ae, mapping, locked, true, env),
        (TType::Dict(pk, pv), TType::Dict(ak, av)) => { unify_tv(pk, ak, mapping, locked, true, env); unify_tv(pv, av, mapping, locked, true, env); }
        (TType::Sequence(pe), TType::Sequence(ae) | TType::List(ae)) => unify_tv(pe, ae, mapping, locked, false, env),
        (TType::Sequence(pe), TType::Tuple { elems, .. }) =>
        {
            let elem_u = if elems.is_empty() { TType::Never } else { crate::types::typesys::make_union(elems.clone()) };
            unify_tv(pe, &elem_u, mapping, locked, false, env);
        }
        (TType::Sequence(pe), TType::Primitive(crate::types::typesys::Primitive::Str)) => unify_tv(pe, &TType::str(), mapping, locked, false, env),
        (TType::Sequence(pe), TType::Primitive(crate::types::typesys::Primitive::Bytes) | TType::Range) => unify_tv(pe, &TType::int(), mapping, locked, false, env),
        (TType::Mapping(pkv), TType::Mapping(akv)) => { unify_tv(&pkv.0, &akv.0, mapping, locked, false, env); unify_tv(&pkv.1, &akv.1, mapping, locked, false, env); }
        (TType::Mapping(pkv), TType::Dict(ak, av)) => { unify_tv(&pkv.0, ak, mapping, locked, false, env); unify_tv(&pkv.1, av, mapping, locked, false, env); }
        (TType::GenericRef(pb), TType::Class(ac)) if pb.0 == ac.name && pb.1.len() == ac.type_args.len() =>
        {
            for (p, a) in pb.1.iter().zip(ac.type_args.iter()) { unify_tv(p, a, mapping, locked, true, env); }
        }
        (TType::Class(pc), TType::Class(ac)) if pc.name == ac.name && pc.type_args.len() == ac.type_args.len() =>
        {
            for (p, a) in pc.type_args.iter().zip(ac.type_args.iter()) { unify_tv(p, a, mapping, locked, true, env); }
        }
        (TType::Class(pc), TType::GenericRef(ab)) if pc.name == ab.0 && pc.type_args.len() == ab.1.len() =>
        {
            for (p, a) in pc.type_args.iter().zip(ab.1.iter()) { unify_tv(p, a, mapping, locked, true, env); }
        }
        (TType::GenericRef(pb), TType::GenericRef(ab)) if pb.0 == ab.0 && pb.1.len() == ab.1.len() =>
        {
            for (p, a) in pb.1.iter().zip(ab.1.iter()) { unify_tv(p, a, mapping, locked, true, env); }
        }
        (TType::Iterable(pe), TType::Iterable(ae)) | (TType::Iterator(pe), TType::Iterator(ae))
        | (TType::Awaitable(pe), TType::Awaitable(ae)) | (TType::Type(pe), TType::Type(ae)) => unify_tv(pe, ae, mapping, locked, in_invariant, env),
        (TType::Tuple { elems: pe, .. }, TType::Tuple { elems: ae, .. }) if pe.len() == ae.len() =>
        {
            for (p, a) in pe.iter().zip(ae.iter()) { unify_tv(p, a, mapping, locked, in_invariant, env); }
        }
        (TType::Func(pf), TType::Func(af)) if pf.params.len() == af.params.len() =>
        {
            for (p, a) in pf.params.iter().zip(af.params.iter()) { unify_tv(&p.ty, &a.ty, mapping, locked, in_invariant, env); }
            unify_tv(&pf.ret, &af.ret, mapping, locked, in_invariant, env);
        }
        _ => {}
    }
}

/// Check 1-arg `type(x)` (3-arg dynamic class creation rejected with `TY301`).
pub(crate) fn check_type_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() == 3 { ctx.expr_error(call, "TY301", "Dynamic class creation via 3-arg type() is forbidden"); return TType::Never; }
    if args.len() != 1 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "type() expects exactly 1 positional argument"); return TType::Type(Box::new(TType::Unknown)); }
    let at = widen_literal(&resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env));
    TType::Type(Box::new(at))
}

/// Special-case `dataclasses.field(default=..., default_factory=...)` using expected field type.
pub(crate) fn check_dataclass_field(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    if !args.is_empty() { for a in args { check_expr(a, ctx, None); } ctx.expr_error(call, "TY204", "dataclasses.field() takes keyword arguments only"); }
    let (mut def_t, mut fac_t) = (None, None);
    for (k, v) in keywords
    {
        match k.as_deref()
        {
            Some("default") => def_t = Some(check_expr(v, ctx, expected)),
            Some("default_factory") =>
            {
                let ft = if let ExprKind::Name(n) = &v.kind
                {
                    if ctx.scopes.lookup(ctx.scope, n).is_none()
                    {
                        match n.as_str()
                        {
                            "list" => Some(TType::List(Box::new(TType::Never))),
                            "set" => Some(TType::Set(Box::new(TType::Never))),
                            "dict" => Some(TType::Dict(Box::new(TType::Never), Box::new(TType::Never))),
                            "tuple" => Some(TType::Tuple { elems: Vec::new(), variadic: false }),
                            _ => None,
                        }
                    }
                    else { None }
                }
                else { None };
                let res = if let Some(c) = ft { c } else
                {
                    let exp_f = expected.map(|e| TType::Func(FuncType { params: Vec::new(), ret: Box::new(e.clone()), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() }));
                    match resolve_type(&check_expr(v, ctx, exp_f.as_ref()), &ctx.type_env)
                    {
                        TType::Func(f) => *f.ret,
                        TType::Type(inner) => *inner,
                        other => { ctx.expr_error(v, "TY204", format!("default_factory must be callable, got '{}'", format_type(&other))); TType::Unknown }
                    }
                };
                fac_t = Some(res);
            }
            Some("init" | "repr" | "compare" | "kw_only") => { check_expr(v, ctx, Some(&TType::bool())); }
            Some("hash" | "metadata") => { check_expr(v, ctx, None); }
            _ => { check_expr(v, ctx, None); ctx.expr_error(v, "TY204", "Unexpected keyword in dataclasses.field()"); }
        }
    }
    if def_t.is_some() && fac_t.is_some() { ctx.expr_error(call, "TY204", "Cannot specify both 'default' and 'default_factory'"); }
    def_t.or(fac_t).or_else(|| expected.cloned()).unwrap_or(TType::Unknown)
}

/// Resolve `Cls[T1, T2]` explicit generic class subscripting in expression position (`#170`).
pub(crate) fn try_type_subscript(inner: &TType, idx_expr: &Expr, span: crate::syntax::token::Span, ctx: &mut CheckContext) -> TType
{
    let items: &[Expr] = match &idx_expr.kind { ExprKind::Tuple(vs) => vs.as_slice(), _ => std::slice::from_ref(idx_expr) };
    let empty_tp = std::collections::BTreeSet::new();
    let r_args: Vec<TType> = items.iter().filter_map(crate::analysis::_base_bind::expr_to_type_node)
        .map(|tn| crate::analysis::type_resolve::resolve_type_node(&tn, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &empty_tp, None))
        .collect();
    let base = resolve_type(inner, &ctx.type_env);
    let name = match &base { TType::Class(c) => c.name.clone(), TType::Interface(i) => i.name.clone(), _ => format_type(&base) };
    if r_args.len() != items.len()
    {
        ctx.span_error(span, "TY204", format!("Invalid type argument in '{name}[...]'"));
        return TType::Type(Box::new(base));
    }
    let inst = crate::analysis::type_subst::instantiate_generic(&base, &r_args, &mut ctx.diagnostics, &ctx.filename, &name, span);
    TType::Type(Box::new(inst))
}
