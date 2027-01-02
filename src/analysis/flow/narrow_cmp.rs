//! Comparison narrowing rules (`in`, `is`, `==`, `!=`) and `boolop` fact invalidation.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::ast_walk::{extract_const_literal, for_each_expr_child};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::flow::facts::NarrowFacts;
use crate::analysis::flow::narrow_rules::{canonical_key, extract_var_name, filter_type};
use crate::analysis::flow::state::walk_expr_mutations;
use crate::syntax::ast::{CmpOp, Expr, ExprKind};
use crate::types::subtyping::{is_assignable, narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, LiteralVal, Primitive, TType};

pub(super) type CmpNarrowParts = (
    HashMap<String, TType>, HashMap<String, TType>,
    HashMap<String, BTreeSet<String>>, HashMap<String, BTreeSet<String>>,
);

fn empty_cmp() -> CmpNarrowParts { (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new()) }

/// Return `(then_vt, else_vt, then_dk, else_dk)` from a single comparison expression (`#79`).
pub(super) fn narrow_compare_parts(cmp: &Expr, lookup_var: &dyn Fn(&str) -> Option<TType>, resolve_cls: &dyn Fn(&Expr) -> Option<TType>, type_env: &TypeEnv) -> CmpNarrowParts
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
        if let (Some(vn), ExprKind::Tuple(es) | ExprKind::List(es) | ExprKind::Set(es)) = (extract_var_name(left), &right.kind)
        {
            if let Some(cur) = lookup_var(vn)
            {
                let lits: Option<Vec<TType>> = es.iter().map(|e| extract_const_literal(e).map(|o| o.map(TType::Literal).unwrap_or_else(TType::none))).collect();
                if let Some(ls) = lits.filter(|v| !v.is_empty())
                {
                    let (cur_r, tgt) = (resolve_type(&cur, type_env), make_union(ls));
                    let pos = filter_type(&cur_r, &tgt, type_env, true);
                    if !matches!(pos, TType::Never)
                    {
                        let neg = filter_type(&cur_r, &tgt, type_env, false);
                        let (tt, et) = if op == CmpOp::In { (pos, if matches!(neg, TType::Never) { cur_r } else { neg }) } else { (if matches!(neg, TType::Never) { cur_r } else { neg }, pos) };
                        return (HashMap::from([(vn.to_string(), tt)]), HashMap::from([(vn.to_string(), et)]), HashMap::new(), HashMap::new());
                    }
                }
            }
        }
        return empty_cmp();
    }
    if matches!(op, CmpOp::Is | CmpOp::IsNot | CmpOp::Eq | CmpOp::NotEq)
    {
        let type_pair = match (&left.kind, &right.kind)
        {
            (ExprKind::Call { func, args, .. }, _) if matches!(&func.kind, ExprKind::Name(n) if n == "type") && args.len() == 1 => extract_var_name(&args[0]).and_then(|vn| resolve_cls(right).map(|t| (vn, t))),
            (_, ExprKind::Call { func, args, .. }) if matches!(&func.kind, ExprKind::Name(n) if n == "type") && args.len() == 1 => extract_var_name(&args[0]).and_then(|vn| resolve_cls(left).map(|t| (vn, t))),
            _ => None,
        };
        if let Some((vn, tgt)) = type_pair
        {
            if let Some(cur) = lookup_var(vn)
            {
                let (cur_r, is_eq) = (resolve_type(&cur, type_env), matches!(op, CmpOp::Is | CmpOp::Eq));
                let (t_t, e_t) = (filter_type(&cur_r, &tgt, type_env, is_eq), filter_type(&cur_r, &tgt, type_env, !is_eq));
                return (HashMap::from([(vn.to_string(), t_t)]), HashMap::from([(vn.to_string(), e_t)]), HashMap::new(), HashMap::new());
            }
        }
    }
    let Some((var_name, val_opt)) = extract_name_const(left, right) else { return empty_cmp(); };
    let Some(cur) = lookup_var(var_name) else { return empty_cmp(); };
    let cur_res = resolve_type(&cur, type_env);
    if val_opt.is_none() && matches!(op, CmpOp::Is | CmpOp::IsNot | CmpOp::Eq | CmpOp::NotEq)
    {
        let is_eq = matches!(op, CmpOp::Is | CmpOp::Eq);
        let (t_t, e_t) = (narrow_none(&cur_res, is_eq), narrow_none(&cur_res, !is_eq));
        let tm = if t_t != cur_res { HashMap::from([(var_name.to_string(), t_t)]) } else { HashMap::new() };
        let em = if e_t != cur_res { HashMap::from([(var_name.to_string(), e_t)]) } else { HashMap::new() };
        return (tm, em, HashMap::new(), HashMap::new());
    }
    if let Some(lit_val) = val_opt
    {
        if matches!(op, CmpOp::Eq | CmpOp::NotEq)
        {
            let has_float = match &cur_res
            {
                TType::Primitive(Primitive::Float) => true,
                TType::Union(ms) => ms.iter().any(|m| matches!(resolve_type(m, type_env), TType::Primitive(Primitive::Float))),
                _ => false,
            };
            if has_float && matches!(lit_val, LiteralVal::Int(_) | LiteralVal::Bool(_))
            {
                let num_only = match narrow_none(&cur_res, false)
                {
                    TType::Union(ms) => make_union(ms.into_iter().filter(|m|
                        matches!(resolve_type(m, type_env), TType::Primitive(Primitive::Float | Primitive::Int | Primitive::Bool) | TType::Literal(LiteralVal::Int(_) | LiteralVal::Bool(_)))
                    ).collect()),
                    other => other,
                };
                let then_t = if op == CmpOp::Eq { if num_only == TType::Never { narrow_none(&cur_res, false) } else { num_only } } else { cur_res.clone() };
                return (HashMap::from([(var_name.to_string(), then_t)]), HashMap::from([(var_name.to_string(), cur_res)]), HashMap::new(), HashMap::new());
            }
            let lit = TType::Literal(lit_val);
            let mut pos = filter_type(&cur_res, &lit, type_env, true);
            if pos == TType::Never && is_assignable(&lit, &cur_res, type_env) { pos = lit.clone(); }
            let mut neg = filter_type(&cur_res, &lit, type_env, false);
            if neg == TType::Never && !matches!(cur_res, TType::Literal(_)) { neg = cur_res; }
            let (then_t, else_t) = if op == CmpOp::Eq { (pos, neg) } else { (neg, pos) };
            return (HashMap::from([(var_name.to_string(), then_t)]), HashMap::from([(var_name.to_string(), else_t)]), HashMap::new(), HashMap::new());
        }
    }
    empty_cmp()
}

fn extract_name_const<'a>(left: &'a Expr, right: &'a Expr) -> Option<(&'a str, Option<LiteralVal>)>
{
    if let (Some(n), Some(c)) = (extract_var_name(left), extract_const_literal(right)) { return Some((n, c)); }
    if let (Some(n), Some(c)) = (extract_var_name(right), extract_const_literal(left)) { return Some((n, c)); }
    None
}

/// Drop facts (including `excluded_int`) invalidated by mutations/calls inside an `and`/`or` operand.
pub(super) fn invalidate_expr_facts_opt(root: &Expr, acc: &mut NarrowFacts, ctx_opt: Option<&CheckContext>)
{
    if acc.is_empty() { return; }
    if let Some(ctx) = ctx_opt
    {
        crate::analysis::effects::invalidate_expr_effects(root, acc, ctx);
        return;
    }
    let (mut vars, mut dicts) = (HashSet::new(), HashSet::new());
    walk_expr_mutations(root, &mut vars, &mut dicts, true);
    for v in &vars { acc.invalidate_var(v); }
    for d in &dicts { acc.remove_dict(d); }
    if acc.dict_names().is_empty() { return; }
    if expr_has_impure_call(root) { acc.clear_dict_keys(); }
}

fn expr_has_impure_call(expr: &Expr) -> bool
{
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        if let ExprKind::Call { func, .. } = &cur.kind
        {
            let safe = match &func.kind
            {
                ExprKind::Name(n) => matches!(n.as_str(), "isinstance" | "len" | "str" | "int" | "float" | "bool" | "bytes" | "abs" | "min" | "max" | "any" | "all" | "type" | "id" | "hash" | "ord" | "chr"),
                ExprKind::Attribute { attr, .. } => matches!(attr.as_str(), "get" | "keys" | "values" | "items" | "copy" | "startswith" | "endswith" | "isdigit" | "isalpha" | "strip" | "lower" | "upper"),
                _ => false,
            };
            if !safe { return true; }
        }
        for_each_expr_child(cur, false, &mut |child| stack.push(child));
    }
    false
}
