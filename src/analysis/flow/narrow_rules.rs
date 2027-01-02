//! `isinstance` and `filter_type` narrowing rules (preserving `#30` and `excluded_int`).

use std::collections::{BTreeSet, HashMap};

use crate::syntax::ast::{Expr, ExprKind, UnaryOp};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, LiteralVal, Primitive, TType};

/// Return a canonical key string for simple dict lookup expressions (`x in d`).
pub fn canonical_key(expr: &Expr) -> Option<String>
{
    match &expr.kind
    {
        ExprKind::Str(s) => Some(format!("lit:str:{s:?}")),
        ExprKind::Int(n) => Some(format!("lit:int:{n}")),
        ExprKind::Unary { op: UnaryOp::Neg, operand } =>
            if let ExprKind::Int(n) = &operand.kind { Some(format!("lit:int:-{n}")) } else { None },
        ExprKind::Bool(b) => Some(format!("lit:bool:{}", if *b { "True" } else { "False" })),
        ExprKind::Name(id) => Some(format!("name:{id}")),
        _ => None,
    }
}

pub(super) fn extract_var_name(expr: &Expr) -> Option<&str>
{
    match &expr.kind
    {
        ExprKind::Name(id) | ExprKind::NamedExpr { target: id, .. } => Some(id.as_str()),
        _ => None,
    }
}

/// Return `true` when runtime type `t` covers `int` (so `not isinstance(x, t)` excludes `int`).
pub(crate) fn target_covers_int(t: &TType, env: &TypeEnv) -> bool
{
    match resolve_type(t, env)
    {
        TType::Primitive(Primitive::Int) | TType::Unknown => true,
        TType::Class(c) => c.name == "object",
        TType::Union(ms) => ms.iter().any(|m| target_covers_int(m, env)),
        _ => false,
    }
}

/// Return `(then_var_types, else_var_types, else_excluded_int)` from `isinstance(var, TypeOrTuple)`.
pub(super) fn narrow_isinstance(
    call: &Expr,
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    not_int: &dyn Fn(&str) -> bool,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
) -> (HashMap<String, TType>, HashMap<String, TType>, BTreeSet<String>)
{
    let ExprKind::Call { func, args, .. } = &call.kind else { return (HashMap::new(), HashMap::new(), BTreeSet::new()); };
    let ExprKind::Name(fname) = &func.kind else { return (HashMap::new(), HashMap::new(), BTreeSet::new()); };
    if fname != "isinstance" || args.len() != 2 { return (HashMap::new(), HashMap::new(), BTreeSet::new()); }
    let Some(var_name) = extract_var_name(&args[0]) else { return (HashMap::new(), HashMap::new(), BTreeSet::new()); };
    let (Some(cur), Some(target)) = (lookup_var(var_name), resolve_cls(&args[1])) else { return (HashMap::new(), HashMap::new(), BTreeSet::new()); };
    let (cur_res, ni) = (resolve_type(&cur, type_env), not_int(var_name));
    let (t_t, e_t) = (filter_type_no_int(&cur_res, &target, type_env, true, ni), filter_type_no_int(&cur_res, &target, type_env, false, ni));
    let then_m = if t_t != cur_res { HashMap::from([(var_name.to_string(), t_t)]) } else { HashMap::new() };
    let else_m = if e_t != cur_res { HashMap::from([(var_name.to_string(), e_t)]) } else { HashMap::new() };
    let neg_ni = if target_covers_int(&target, type_env) { BTreeSet::from([var_name.to_string()]) } else { BTreeSet::new() };
    (then_m, else_m, neg_ni)
}

fn is_object_target(target: &TType) -> bool
{
    matches!(target, TType::Unknown) || matches!(target, TType::Class(c) if c.name == "object")
}

fn is_bare_container(cur: &TType, target: &TType) -> bool
{
    match (cur, target)
    {
        (TType::List(_), TType::List(te)) => matches!(**te, TType::Unknown),
        (TType::Set(_), TType::Set(te)) => matches!(**te, TType::Unknown),
        (TType::Dict(_, _) | TType::TypedDict(_), TType::Dict(tk, tv)) => matches!(**tk, TType::Unknown) && matches!(**tv, TType::Unknown),
        (TType::Tuple { .. }, TType::Tuple { elems, variadic: true }) => elems.len() == 1 && matches!(elems[0], TType::Unknown),
        _ => false,
    }
}

/// Narrow `cur` by keeping (`keep=true`) or subtracting (`keep=false`) types matching runtime `target`.
pub fn filter_type(cur: &TType, target: &TType, env: &TypeEnv, keep: bool) -> TType
{
    filter_type_no_int(cur, target, env, keep, false)
}

pub(crate) fn filter_type_no_int(cur: &TType, target: &TType, env: &TypeEnv, keep: bool, no_int: bool) -> TType
{
    if matches!(cur, TType::Never | TType::Error) { return cur.clone(); }
    if is_object_target(target) { return if keep { cur.clone() } else { TType::Never }; }
    if matches!(cur, TType::Unknown) { return if keep { target.clone() } else { cur.clone() }; }
    if let TType::Union(ms) = cur
    {
        let u = make_union(ms.iter().map(|m| filter_type_no_int(m, target, env, keep, no_int)).collect());
        if keep && matches!(u, TType::Never) && matches!(resolve_type(target, env), TType::Class(_)) && is_assignable(target, cur, env)
        {
            return target.clone();
        }
        return u;
    }
    if matches!(resolve_type(cur, env), TType::Class(_)) && is_assignable(cur, target, env)
    {
        return if keep { cur.clone() } else { TType::Never };
    }
    if let TType::Union(ts) = target
    {
        if keep { return make_union(ts.iter().map(|m| filter_type_no_int(cur, m, env, true, no_int)).collect()); }
        let mut acc = cur.clone();
        let mut seen_int = no_int;
        for _ in 0..=ts.len()
        {
            let mut cur_ni = seen_int;
            let next = ts.iter().fold(acc.clone(), |a, m| { let r = filter_type_no_int(&a, m, env, false, cur_ni); if target_covers_int(m, env) { cur_ni = true; } r });
            if next == acc && cur_ni == seen_int { break; }
            acc = next;
            seen_int = cur_ni;
        }
        return acc;
    }
    let (cur_r, tgt_r) = (resolve_type(cur, env), resolve_type(target, env));
    if let TType::TypeVar { bound, .. } = &cur_r
    {
        return if !keep { cur.clone() } else if let Some(b) = bound { filter_type_no_int(b, &tgt_r, env, true, no_int) } else { target.clone() };
    }
    if let (TType::Class(cc), TType::Class(tc)) = (&cur_r, &tgt_r)
    {
        if cc.def_id == tc.def_id && !cc.type_args.is_empty() && tc.type_args.is_empty()
        {
            return if keep { cur.clone() } else { TType::Never };
        }
    }
    if is_bare_container(&cur_r, &tgt_r) { return if keep { cur.clone() } else { TType::Never }; }
    match (&cur_r, &tgt_r)
    {
        (TType::Primitive(Primitive::Bool) | TType::Literal(LiteralVal::Bool(_)), TType::Primitive(Primitive::Int | Primitive::Float))
        | (TType::Primitive(Primitive::Int | Primitive::Float) | TType::Literal(LiteralVal::Int(_)), TType::Primitive(Primitive::Bool))
        | (TType::Primitive(Primitive::Int) | TType::Literal(LiteralVal::Int(_)), TType::Primitive(Primitive::Float)) =>
            return if keep { TType::Never } else { cur.clone() },
        (TType::Primitive(Primitive::Float), TType::Primitive(Primitive::Float)) => return if keep { TType::float() } else if no_int { TType::Never } else { TType::int() },
        (TType::Primitive(Primitive::Float), TType::Primitive(Primitive::Int)) => return if keep { TType::int() } else { TType::float() },
        (TType::Primitive(Primitive::Bool), TType::Literal(LiteralVal::Bool(b))) if !keep => return TType::Literal(LiteralVal::Bool(!b)),
        _ => {}
    }
    if keep
    {
        if is_assignable(&cur_r, &tgt_r, env) { cur.clone() }
        else if is_assignable(&tgt_r, &cur_r, env) { target.clone() }
        else { TType::Never }
    }
    else if is_assignable(&cur_r, &tgt_r, env) { TType::Never } else { cur.clone() }
}
