//! Type-aware dict alias checks and implicit dunder/iterator/decorator invalidation (`#255`, `#257`).

use crate::analysis::_call_inval_ext::invalidate_member_on_facts;
use crate::analysis::_closure_inval::{invalidate_all_nl_gl, invalidate_call_vars_full};
use crate::analysis::_dict_mutators::{call_may_mutate_dict, expr_exposes_name};
use crate::analysis::_dunder_ops::binop_dunders;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::narrowing::NarrowFacts;
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{CmpOp, Expr, ExprKind, FStringPart, UnaryOp};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{Primitive, TType};

/// Return `true` when `a` is an eager concrete container or built-in wrapper over eager containers (`#255`).
pub(crate) fn is_eager_builtin_iter_arg(a: &Expr, ctx: &CheckContext) -> bool
{
    if let ExprKind::Call { func, args, keywords } = &a.kind
    {
        if keywords.is_empty() && matches!(&func.kind, ExprKind::Name(n) if matches!(n.as_str(), "reversed" | "enumerate" | "zip" | "iter") && ctx.scopes.lookup(ctx.scope, n).is_none())
        {
            return args.iter().all(|ia| is_eager_builtin_iter_arg(ia, ctx));
        }
    }
    let Some(t) = ctx.expr_types.get(&a.id) else { return false; };
    match resolve_type(t, &ctx.type_env)
    {
        TType::List(_) | TType::Tuple { .. } | TType::Set(_) | TType::Dict(_, _) | TType::TypedDict(_)
        | TType::Range | TType::DictView(_) | TType::Literal(_) | TType::Never
        | TType::Primitive(Primitive::Str | Primitive::Bytes | Primitive::Int | Primitive::Float | Primitive::Bool | Primitive::None) => true,
        TType::Union(ms) => ms.iter().all(|m| matches!(resolve_type(m, &ctx.type_env), TType::List(_) | TType::Tuple { .. } | TType::Set(_) | TType::Dict(_, _) | TType::TypedDict(_) | TType::Range | TType::DictView(_) | TType::Literal(_) | TType::Never | TType::Primitive(_))),
        _ => false,
    }
}

fn types_may_overlap(a: &TType, b: &TType, env: &TypeEnv) -> bool
{
    let (ar, br) = (resolve_type(a, env), resolve_type(b, env));
    if matches!(ar, TType::Unknown | TType::Never | TType::TypeVar { .. }) || matches!(br, TType::Unknown | TType::Never | TType::TypeVar { .. }) { return true; }
    if let TType::Union(ms) = &ar { return ms.iter().any(|m| types_may_overlap(m, &br, env)); }
    if let TType::Union(ms) = &br { return ms.iter().any(|m| types_may_overlap(&ar, m, env)); }
    is_assignable(&ar, &br, env) || is_assignable(&br, &ar, env)
}

/// Return `true` if two dict-like types can possibly refer to the same runtime object (`#255`).
pub(crate) fn dict_types_may_alias(e_ty: &TType, d_ty: &TType, env: &TypeEnv) -> bool
{
    let (er, dr) = (resolve_type(e_ty, env), resolve_type(d_ty, env));
    if matches!(er, TType::Unknown | TType::Never | TType::TypeVar { .. } | TType::Mapping(_) | TType::Class(_) | TType::Interface(_))
        || matches!(dr, TType::Unknown | TType::Never | TType::TypeVar { .. } | TType::Mapping(_) | TType::Class(_) | TType::Interface(_)) { return true; }
    if let TType::Union(ms) = &er { return ms.iter().any(|m| dict_types_may_alias(m, &dr, env)); }
    if let TType::Union(ms) = &dr { return ms.iter().any(|m| dict_types_may_alias(&er, m, env)); }
    match (&er, &dr)
    {
        (TType::Dict(ek, ev), TType::Dict(dk, dv)) => types_may_overlap(ek, dk, env) && types_may_overlap(ev, dv, env),
        (TType::Dict(ek, ev), TType::TypedDict(s)) | (TType::TypedDict(s), TType::Dict(ek, ev)) =>
            types_may_overlap(ek, &TType::str(), env) && (s.fields.is_empty() || s.fields.iter().any(|f| types_may_overlap(ev, &f.ty, env))),
        (TType::TypedDict(_), TType::TypedDict(_)) => true,
        _ => false,
    }
}

/// Return `true` if mutating dict expression `e_expr: e_ty` may alias narrowed dict `dname` (`#255`).
pub(crate) fn dict_var_may_alias(e_ty: &TType, e_expr: &Expr, dname: &str, ctx: &CheckContext) -> bool
{
    if expr_exposes_name(e_expr, dname) { return true; }
    let Some(d_ty) = ctx.lookup_var(dname) else { return true; };
    dict_types_may_alias(e_ty, &d_ty, &ctx.type_env)
}

/// Invalidate `facts` for each dunder in `dunders` defined on `ty` (or any union member) (`#257`).
pub(crate) fn invalidate_dunders_on_facts(ty: &TType, dunders: &[&str], facts: &mut NarrowFacts, ctx: &CheckContext) -> Vec<String>
{
    let res = resolve_type(ty, &ctx.type_env);
    match &res
    {
        TType::Union(ms) => ms.iter().flat_map(|m| invalidate_dunders_on_facts(m, dunders, facts, ctx)).collect(),
        TType::Class(_) =>
        {
            let b = collect_class_bundle(&res, &ctx.type_env);
            dunders.iter().filter(|d| b.methods.contains_key(**d)).flat_map(|d| invalidate_member_on_facts(&res, d, facts, ctx)).collect()
        }
        TType::Interface(_) => invalidate_member_on_facts(&res, dunders.first().copied().unwrap_or("__call__"), facts, ctx),
        _ => Vec::new(),
    }
}

/// Apply `invalidate_dunders_on_facts` directly onto `ctx.facts` (`#257`).
pub(crate) fn invalidate_dunders_if_defined(ty: &TType, dunders: &[&str], ctx: &mut CheckContext)
{
    let mut facts = std::mem::take(&mut ctx.facts);
    let dropped = invalidate_dunders_on_facts(ty, dunders, &mut facts, ctx);
    ctx.facts = facts;
    for v in dropped { ctx.facts.excluded_int.remove(&v); ctx.record_loop_write(&v); }
}

/// Recursively invalidate `dunders` for `ty` and nested container element/key/value types (`#262`).
pub(crate) fn invalidate_nested_dunders_on_facts(ty: &TType, dunders: &[&str], facts: &mut NarrowFacts, ctx: &CheckContext, depth: usize) -> Vec<String>
{
    if depth > 16 { return Vec::new(); }
    match resolve_type(ty, &ctx.type_env)
    {
        TType::Class(_) | TType::Interface(_) => invalidate_dunders_on_facts(ty, dunders, facts, ctx),
        TType::Union(ms) => ms.iter().flat_map(|m| invalidate_nested_dunders_on_facts(m, dunders, facts, ctx, depth + 1)).collect(),
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::DictView(e) => invalidate_nested_dunders_on_facts(&e, dunders, facts, ctx, depth + 1),
        TType::Tuple { elems, .. } => elems.iter().flat_map(|e| invalidate_nested_dunders_on_facts(e, dunders, facts, ctx, depth + 1)).collect(),
        TType::Dict(k, v) => { let mut d = invalidate_nested_dunders_on_facts(&k, dunders, facts, ctx, depth + 1); d.extend(invalidate_nested_dunders_on_facts(&v, dunders, facts, ctx, depth + 1)); d }
        TType::Mapping(kv) => { let mut d = invalidate_nested_dunders_on_facts(&kv.0, dunders, facts, ctx, depth + 1); d.extend(invalidate_nested_dunders_on_facts(&kv.1, dunders, facts, ctx, depth + 1)); d }
        TType::TypedDict(s) => s.fields.iter().flat_map(|f| invalidate_nested_dunders_on_facts(&f.ty, dunders, facts, ctx, depth + 1)).collect(),
        _ => Vec::new(),
    }
}

/// Apply `invalidate_nested_dunders_on_facts` directly onto `ctx.facts` (`#262`).
pub(crate) fn invalidate_nested_dunders(ty: &TType, dunders: &[&str], ctx: &mut CheckContext)
{
    let mut facts = std::mem::take(&mut ctx.facts);
    let dropped = invalidate_nested_dunders_on_facts(ty, dunders, &mut facts, ctx, 0);
    ctx.facts = facts;
    for v in dropped { ctx.facts.excluded_int.remove(&v); ctx.record_loop_write(&v); }
}

/// Invalidate narrowing when formatting an f-string interpolation (`__format__`/`__str__`/`__repr__`).
pub(crate) fn invalidate_fstring_interp(ty: &TType, ctx: &mut CheckContext) { invalidate_nested_dunders(ty, &["__format__", "__str__", "__repr__"], ctx); }

/// Invalidate narrowing when iterating `iter_expr: ty` in `for`, `async for`, or `in` (`#257`).
pub(crate) fn invalidate_iter_access(ty: &TType, iter_expr: &Expr, is_async: bool, ctx: &mut CheckContext)
{
    let res = resolve_type(ty, &ctx.type_env);
    let (it_m, nx_m) = if is_async { ("__aiter__", "__anext__") } else { ("__iter__", "__next__") };
    match &res
    {
        TType::Union(ms) => for m in ms { invalidate_iter_access(m, iter_expr, is_async, ctx); },
        TType::Class(_) =>
        {
            invalidate_dunders_if_defined(&res, &[it_m], ctx);
            if let Some(m) = collect_class_bundle(&res, &ctx.type_env).methods.get(it_m)
            {
                let ret = resolve_type(&m.ret, &ctx.type_env);
                if matches!(ret, TType::Class(_) | TType::Interface(_)) { invalidate_dunders_if_defined(&ret, &[nx_m], ctx); }
            }
        }
        TType::Interface(_) => invalidate_dunders_if_defined(&res, &[it_m], ctx),
        TType::Iterator(_) | TType::Iterable(_) => if !is_eager_builtin_iter_arg(iter_expr, ctx) { invalidate_all_nl_gl(ctx); },
        _ => {}
    }
}

/// Invalidate `ctx.facts` when applying a user decorator expression `dec` (`#257`).
pub(crate) fn invalidate_decorator_call(dec: &Expr, ctx: &mut CheckContext)
{
    let drop_ds: Vec<String> = ctx.facts.dict_keys.keys().filter(|d| call_may_mutate_dict(dec, &[], &[], d, ctx)).cloned().collect();
    for d in drop_ds { ctx.facts.dict_keys.remove(&d); }
    invalidate_call_vars_full(dec, &[], &[], dec.span, ctx);
}

/// Invalidate `facts` for implicit dunder calls inside a single expression node (`#257`).
pub(crate) fn invalidate_implicit_expr_op(cur: &Expr, facts: &mut NarrowFacts, ctx: &CheckContext)
{
    match &cur.kind
    {
        ExprKind::Binary { op, left, right } => if let Some((fwd, rev)) = binop_dunders(*op)
        {
            if let Some(lt) = ctx.expr_types.get(&left.id) { invalidate_dunders_on_facts(lt, &[fwd], facts, ctx); }
            if let Some(rt) = ctx.expr_types.get(&right.id) { invalidate_dunders_on_facts(rt, &[rev], facts, ctx); }
        },
        ExprKind::Unary { op, operand } => if let Some(ot) = ctx.expr_types.get(&operand.id)
        {
            let ds: &[&str] = match op { UnaryOp::Neg => &["__neg__"], UnaryOp::Pos => &["__pos__"], UnaryOp::BitNot => &["__invert__"], UnaryOp::Not => &["__bool__", "__len__"] };
            invalidate_dunders_on_facts(ot, ds, facts, ctx);
        },
        ExprKind::Compare { left, ops, comparators } =>
        {
            let mut prev = left.as_ref();
            for (op, comp) in ops.iter().zip(comparators.iter())
            {
                let (pt, ct) = (ctx.expr_types.get(&prev.id), ctx.expr_types.get(&comp.id));
                match op
                {
                    CmpOp::Lt => { if let Some(t) = pt { invalidate_dunders_on_facts(t, &["__lt__"], facts, ctx); } if let Some(t) = ct { invalidate_dunders_on_facts(t, &["__gt__"], facts, ctx); } }
                    CmpOp::LtE => { if let Some(t) = pt { invalidate_dunders_on_facts(t, &["__le__"], facts, ctx); } if let Some(t) = ct { invalidate_dunders_on_facts(t, &["__ge__"], facts, ctx); } }
                    CmpOp::Gt => { if let Some(t) = pt { invalidate_dunders_on_facts(t, &["__gt__"], facts, ctx); } if let Some(t) = ct { invalidate_dunders_on_facts(t, &["__lt__"], facts, ctx); } }
                    CmpOp::GtE => { if let Some(t) = pt { invalidate_dunders_on_facts(t, &["__ge__"], facts, ctx); } if let Some(t) = ct { invalidate_dunders_on_facts(t, &["__le__"], facts, ctx); } }
                    CmpOp::Eq => { if let Some(t) = pt { invalidate_nested_dunders_on_facts(t, &["__eq__"], facts, ctx, 0); } if let Some(t) = ct { invalidate_nested_dunders_on_facts(t, &["__eq__"], facts, ctx, 0); } }
                    CmpOp::NotEq => { if let Some(t) = pt { invalidate_nested_dunders_on_facts(t, &["__ne__", "__eq__"], facts, ctx, 0); } if let Some(t) = ct { invalidate_nested_dunders_on_facts(t, &["__ne__", "__eq__"], facts, ctx, 0); } }
                    CmpOp::In | CmpOp::NotIn => { if let Some(t) = pt { invalidate_nested_dunders_on_facts(t, &["__hash__", "__eq__"], facts, ctx, 0); } if let Some(t) = ct { invalidate_dunders_on_facts(t, &["__contains__", "__iter__"], facts, ctx); } },
                    _ => {}
                }
                prev = comp;
            }
        }
        ExprKind::Set(es) => for e in es { if let Some(t) = ctx.expr_types.get(&e.id) { invalidate_nested_dunders_on_facts(t, &["__hash__", "__eq__"], facts, ctx, 0); } },
        ExprKind::Dict(es) => for (k, _) in es { if let Some(ke) = k { if let Some(t) = ctx.expr_types.get(&ke.id) { invalidate_nested_dunders_on_facts(t, &["__hash__", "__eq__"], facts, ctx, 0); } } },
        ExprKind::Subscript { value, .. } => if let Some(vt) = ctx.expr_types.get(&value.id) { invalidate_dunders_on_facts(vt, &["__getitem__"], facts, ctx); },
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: sub, .. } = p { if let Some(st) = ctx.expr_types.get(&sub.id) { invalidate_nested_dunders_on_facts(st, &["__format__", "__str__", "__repr__"], facts, ctx, 0); } } },
        _ => {}
    }
}
