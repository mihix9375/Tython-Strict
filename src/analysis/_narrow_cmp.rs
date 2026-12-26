//! Comparison narrowing rules for `analysis::narrowing` (`#79`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_narrow_rules::{canonical_key, extract_var_name, filter_type};
use crate::syntax::ast::{CmpOp, Expr, ExprKind, UnaryOp};
use crate::types::subtyping::{is_assignable, narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::{LiteralVal, Primitive, TType};

pub(super) type CmpNarrowParts = (
    HashMap<String, TType>, HashMap<String, TType>,
    HashMap<String, BTreeSet<String>>, HashMap<String, BTreeSet<String>>,
);

fn empty_cmp() -> CmpNarrowParts { (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new()) }

/// Return `(then_vt, else_vt, then_dk, else_dk)` from a single comparison expression (`#79`).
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
        let (t_t, e_t) = (narrow_none(&cur_res, is_eq), narrow_none(&cur_res, !is_eq));
        let tm = if t_t != cur_res { HashMap::from([(var_name.to_string(), t_t)]) } else { HashMap::new() };
        let em = if e_t != cur_res { HashMap::from([(var_name.to_string(), e_t)]) } else { HashMap::new() };
        return (tm, em, HashMap::new(), HashMap::new());
    }
    if let Some(lit_val) = val_opt
    {
        if matches!(op, CmpOp::Eq | CmpOp::NotEq)
        {
            // Python `1.0 == 1` and `1.0 == True` are true, so never narrow `float` to `int`/`bool` (`#79`).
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
                    TType::Union(ms) => crate::types::typesys::make_union(ms.into_iter().filter(|m|
                        matches!(resolve_type(m, type_env), TType::Primitive(Primitive::Float | Primitive::Int | Primitive::Bool) | TType::Literal(LiteralVal::Int(_) | LiteralVal::Bool(_)))
                    ).collect()),
                    other => other,
                };
                let then_t = if op == CmpOp::Eq { if num_only == TType::Never { narrow_none(&cur_res, false) } else { num_only } } else { cur_res.clone() };
                let else_t = cur_res;
                return (
                    HashMap::from([(var_name.to_string(), then_t)]),
                    HashMap::from([(var_name.to_string(), else_t)]),
                    HashMap::new(), HashMap::new(),
                );
            }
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

/// Drop `dict_keys` and `var_types` invalidated by mutations/calls inside an `and`/`or` operand (`#197`, `#222`, `#251`, `#252`).
pub(super) fn invalidate_expr_facts_opt(
    root: &Expr, acc: &mut crate::analysis::narrowing::NarrowFacts,
    ctx_opt: Option<&crate::analysis::check_ctx::CheckContext>,
)
{
    if acc.dict_keys.is_empty() && acc.var_types.is_empty() { return; }
    if let Some(ctx) = ctx_opt
    {
        crate::analysis::_call_inval_ext::invalidate_expr_facts(root, acc, ctx);
        return;
    }
    let (mut vars, mut dicts) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    crate::analysis::_flow_merge::walk_expr_mutations(root, &mut vars, &mut dicts, true);
    for v in &vars { *acc = crate::analysis::narrowing::drop_var_facts(acc, v); }
    for d in &dicts { acc.dict_keys.remove(d); }
    if !acc.dict_keys.is_empty() && expr_has_impure_call(root) { acc.dict_keys.clear(); }
}

fn expr_has_impure_call(expr: &Expr) -> bool
{
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Call { func, args, keywords } =>
            {
                let safe = match &func.kind
                {
                    ExprKind::Name(n) => matches!(n.as_str(), "isinstance" | "len" | "str" | "int" | "float" | "bool" | "bytes" | "abs" | "min" | "max" | "any" | "all" | "type" | "id" | "hash" | "ord" | "chr"),
                    ExprKind::Attribute { attr, .. } => matches!(attr.as_str(), "get" | "keys" | "values" | "items" | "copy" | "startswith" | "endswith" | "isdigit" | "isalpha" | "strip" | "lower" | "upper"),
                    _ => false,
                };
                if !safe { return true; }
                stack.extend(args.iter());
                for (_, kv) in keywords { stack.push(kv); }
            }
            ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => stack.extend(values.iter()),
            ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
            ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
            ExprKind::Unary { operand, .. } => stack.push(operand),
            ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
            _ => {}
        }
    }
    false
}
