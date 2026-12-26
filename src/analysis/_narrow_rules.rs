//! Comparison and `isinstance` narrowing rules for `analysis::narrowing`.

use std::collections::HashMap;

use crate::syntax::ast::{Expr, ExprKind, UnaryOp};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, LiteralVal, Primitive, TType};

pub(super) use crate::analysis::_narrow_cmp::narrow_compare_parts;

/// Return a canonical key string for simple dict lookup expressions (`x in d`).
pub fn canonical_key(expr: &Expr) -> Option<String>
{
    match &expr.kind
    {
        ExprKind::Str(s) => Some(format!("lit:str:{s:?}")),
        ExprKind::Int(n) => Some(format!("lit:int:{n}")),
        ExprKind::Unary { op: UnaryOp::Neg, operand } =>
        {
            if let ExprKind::Int(n) = &operand.kind { Some(format!("lit:int:-{n}")) } else { None }
        }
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

/// Return `(then_var_types, else_var_types)` from `isinstance(var, TypeOrTuple)`.
pub(super) fn narrow_isinstance(
    call: &Expr,
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
) -> (HashMap<String, TType>, HashMap<String, TType>)
{
    let ExprKind::Call { func, args, .. } = &call.kind else { return (HashMap::new(), HashMap::new()); };
    let ExprKind::Name(fname) = &func.kind else { return (HashMap::new(), HashMap::new()); };
    if fname != "isinstance" || args.len() != 2 { return (HashMap::new(), HashMap::new()); }
    let Some(var_name) = extract_var_name(&args[0]) else { return (HashMap::new(), HashMap::new()); };
    let (Some(cur), Some(target)) = (lookup_var(var_name), resolve_cls(&args[1])) else { return (HashMap::new(), HashMap::new()); };
    let cur_res = resolve_type(&cur, type_env);
    let (t_t, e_t) = (filter_type(&cur_res, &target, type_env, true), filter_type(&cur_res, &target, type_env, false));
    let then_m = if t_t != cur_res { HashMap::from([(var_name.to_string(), t_t)]) } else { HashMap::new() };
    let else_m = if e_t != cur_res { HashMap::from([(var_name.to_string(), e_t)]) } else { HashMap::new() };
    (then_m, else_m)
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
    if matches!(cur, TType::Never) { return TType::Never; }
    if is_object_target(target) { return if keep { cur.clone() } else { TType::Never }; }
    if matches!(cur, TType::Unknown) { return if keep { target.clone() } else { cur.clone() }; }
    if let TType::Union(ms) = cur { return make_union(ms.iter().map(|m| filter_type(m, target, env, keep)).collect()); }
    if let TType::Union(ts) = target
    {
        if keep { return make_union(ts.iter().map(|m| filter_type(cur, m, env, true)).collect()); }
        let mut acc = cur.clone();
        for _ in 0..=ts.len()
        {
            let next = ts.iter().fold(acc.clone(), |a, m| filter_type(&a, m, env, false));
            if next == acc { break; }
            acc = next;
        }
        return acc;
    }
    let (cur_r, tgt_r) = (resolve_type(cur, env), resolve_type(target, env));
    if let TType::TypeVar { bound, .. } = &cur_r
    {
        return if !keep { cur.clone() } else if let Some(b) = bound { filter_type(b, &tgt_r, env, true) } else { target.clone() };
    }
    if is_bare_container(&cur_r, &tgt_r) { return if keep { cur.clone() } else { TType::Never }; }
    match (&cur_r, &tgt_r)
    {
        (TType::Primitive(Primitive::Bool) | TType::Literal(LiteralVal::Bool(_)), TType::Primitive(Primitive::Int | Primitive::Float))
        | (TType::Primitive(Primitive::Int | Primitive::Float) | TType::Literal(LiteralVal::Int(_)), TType::Primitive(Primitive::Bool))
        | (TType::Primitive(Primitive::Int) | TType::Literal(LiteralVal::Int(_)), TType::Primitive(Primitive::Float)) =>
        {
            return if keep { TType::Never } else { cur.clone() };
        }
        (TType::Primitive(Primitive::Float), TType::Primitive(Primitive::Float)) => return if keep { TType::float() } else { TType::int() },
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
