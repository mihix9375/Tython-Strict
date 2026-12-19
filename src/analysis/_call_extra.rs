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
        (TType::Class(pc), TType::Class(ac)) if pc.name == ac.name && pc.type_args.len() == ac.type_args.len() =>
        {
            for (p, a) in pc.type_args.iter().zip(ac.type_args.iter()) { unify_tv(p, a, mapping, locked, true, env); }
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
                    let exp_f = expected.map(|e| TType::Func(FuncType { params: Vec::new(), ret: Box::new(e.clone()), type_params: Vec::new(), is_async: false, any_params: false }));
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
