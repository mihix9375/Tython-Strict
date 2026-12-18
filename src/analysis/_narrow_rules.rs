//! Comparison and `isinstance` narrowing rules for `analysis::narrowing`.

use std::collections::{BTreeSet, HashMap};

use crate::syntax::ast::{CmpOp, Expr, ExprKind, UnaryOp};
use crate::types::subtyping::{is_assignable, narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, LiteralVal, Primitive, TType};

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
    let then_m = HashMap::from([(var_name.to_string(), filter_type(&cur_res, &target, type_env, true))]);
    let else_m = HashMap::from([(var_name.to_string(), filter_type(&cur_res, &target, type_env, false))]);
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
        return ts.iter().fold(cur.clone(), |acc, m| filter_type(&acc, m, env, false));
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

pub(super) type CmpNarrowParts = (
    HashMap<String, TType>, HashMap<String, TType>,
    HashMap<String, BTreeSet<String>>, HashMap<String, BTreeSet<String>>,
);

fn empty_cmp() -> CmpNarrowParts { (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new()) }

/// Return `(then_vt, else_vt, then_dk, else_dk)` from a single comparison expression.
pub(super) fn narrow_compare_parts(cmp: &Expr, lookup_var: &dyn Fn(&str) -> Option<TType>, type_env: &TypeEnv) -> CmpNarrowParts
{
    let ExprKind::Compare { left, ops, comparators } = &cmp.kind else { return empty_cmp(); };
    if ops.len() != 1 || comparators.len() != 1 { return empty_cmp(); }
    let (op, right) = (ops[0], &comparators[0]);
    if matches!(op, CmpOp::In | CmpOp::NotIn)
    {
        if let (ExprKind::Name(dict_name), Some(key)) = (&right.kind, canonical_key(left))
        {
            let dk = HashMap::from([(dict_name.clone(), BTreeSet::from([key]))]);
            return if op == CmpOp::In { (HashMap::new(), HashMap::new(), dk, HashMap::new()) }
            else { (HashMap::new(), HashMap::new(), HashMap::new(), dk) };
        }
        return empty_cmp();
    }
    let Some((var_name, val_opt)) = extract_name_const(left, right) else { return empty_cmp(); };
    let Some(cur) = lookup_var(var_name) else { return empty_cmp(); };
    let cur_res = resolve_type(&cur, type_env);
    if val_opt.is_none() && matches!(op, CmpOp::Is | CmpOp::IsNot | CmpOp::Eq | CmpOp::NotEq)
    {
        let is_eq = matches!(op, CmpOp::Is | CmpOp::Eq);
        return (
            HashMap::from([(var_name.to_string(), narrow_none(&cur_res, is_eq))]),
            HashMap::from([(var_name.to_string(), narrow_none(&cur_res, !is_eq))]),
            HashMap::new(), HashMap::new(),
        );
    }
    if let Some(lit_val) = val_opt
    {
        if matches!(op, CmpOp::Eq | CmpOp::NotEq)
        {
            let lit = TType::Literal(lit_val);
            let mut pos = filter_type(&cur_res, &lit, type_env, true);
            if pos == TType::Never && is_assignable(&lit, &cur_res, type_env) { pos = lit.clone(); }
            let mut neg = filter_type(&cur_res, &lit, type_env, false);
            if neg == TType::Never && !matches!(cur_res, TType::Literal(_)) { neg = cur_res; }
            let (then_t, else_t) = if op == CmpOp::Eq { (pos, neg) } else { (neg, pos) };
            return (
                HashMap::from([(var_name.to_string(), then_t)]),
                HashMap::from([(var_name.to_string(), else_t)]),
                HashMap::new(), HashMap::new(),
            );
        }
    }
    empty_cmp()
}

fn extract_const(expr: &Expr) -> Option<Option<LiteralVal>>
{
    match &expr.kind
    {
        ExprKind::NoneLit => Some(None),
        ExprKind::Bool(b) => Some(Some(LiteralVal::Bool(*b))),
        ExprKind::Int(n) => n.parse::<i128>().ok().map(|v| Some(LiteralVal::Int(v))),
        ExprKind::Str(s) => Some(Some(LiteralVal::Str(s.clone()))),
        ExprKind::Unary { op: UnaryOp::Neg, operand } => match &operand.kind
        {
            ExprKind::Int(n) => format!("-{n}").parse::<i128>().ok().map(|v| Some(LiteralVal::Int(v))),
            _ => None,
        },
        _ => None,
    }
}

fn extract_name_const<'a>(left: &'a Expr, right: &'a Expr) -> Option<(&'a str, Option<LiteralVal>)>
{
    if let (Some(n), Some(c)) = (extract_var_name(left), extract_const(right)) { return Some((n, c)); }
    if let (Some(n), Some(c)) = (extract_var_name(right), extract_const(left)) { return Some((n, c)); }
    None
}
