//! Per-dict key-mutation checks and module-level dict-mutator summary (`#222`, `#251`).

use std::collections::{HashSet, VecDeque};

use crate::analysis::_call_inval_ext::is_key_preserving_call;
use crate::analysis::_order_check::{find_dep_key, ModuleDeps};
use crate::analysis::_order_extra::is_fully_local_class;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, ParamNode, Stmt, StmtKind, SubscriptSlice, TypeNode};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Return `true` if `expr` directly exposes `name` (not merely indexing `name[k]`) (`#222`).
pub(crate) fn expr_exposes_name(expr: &Expr, name: &str) -> bool
{
    match &expr.kind
    {
        ExprKind::Name(n) => n == name,
        ExprKind::Subscript { value, slice } =>
        {
            let idx_hit = match slice.as_ref()
            {
                SubscriptSlice::Index(i) => expr_exposes_name(i, name),
                SubscriptSlice::Slice { lower, upper, step } => [lower, upper, step].into_iter().flatten().any(|p| expr_exposes_name(p, name)),
            };
            idx_hit || (!matches!(&value.kind, ExprKind::Name(n) if n == name) && expr_exposes_name(value, name))
        }
        ExprKind::Tuple(es) | ExprKind::List(es) | ExprKind::Set(es) | ExprKind::BoolOp { values: es, .. } => es.iter().any(|e| expr_exposes_name(e, name)),
        ExprKind::Dict(es) => es.iter().any(|(k, v)| k.as_ref().is_some_and(|ke| expr_exposes_name(ke, name)) || expr_exposes_name(v, name)),
        ExprKind::Starred(i) | ExprKind::NamedExpr { value: i, .. } => expr_exposes_name(i, name),
        ExprKind::IfExp { body, orelse, .. } => expr_exposes_name(body, name) || expr_exposes_name(orelse, name),
        _ => false,
    }
}

/// Return `true` if transitive deps from `start` reach `fn_dict_mutators` or (non-empty) `dname`.
pub(crate) fn dep_reaches_dict_mut_or_name(start: &str, dname: &str, ctx: &CheckContext) -> bool
{
    let first = find_dep_key(start, &ctx.module_deps).unwrap_or_else(|| start.to_string());
    let (mut vis, mut q) = (HashSet::new(), VecDeque::from([first]));
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        if ctx.module_deps.fn_dict_mutators.contains(&cur) { return true; }
        if let Some(ds) = ctx.module_deps.fn_deps.get(&cur)
        {
            for d in ds
            {
                if !dname.is_empty() && d == dname { return true; }
                if let Some(k) = find_dep_key(d, &ctx.module_deps) { q.push_back(k); }
                if let Some(ik) = find_dep_key(&format!("{d}.__init__"), &ctx.module_deps) { q.push_back(ik); }
            }
        }
    }
    false
}

/// Return `true` if calling `func(*args, **keywords)` may remove keys from `dname` (`#222`, `#251`, `#255`).
pub(crate) fn call_may_mutate_dict(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], dname: &str, ctx: &CheckContext) -> bool
{
    if is_key_preserving_call(func, args, keywords, ctx) { return false; }
    if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if matches!(attr.as_str(), "pop" | "clear" | "popitem") { if let Some(vt) = ctx.expr_types.get(&value.id) { if matches!(resolve_type(vt, &ctx.type_env), TType::Dict(_, _) | TType::TypedDict(_)) { return crate::analysis::_implicit_inval::dict_var_may_alias(vt, value, dname, ctx); } } }
        return true;
    }
    let ExprKind::Name(fn_n) = &func.kind else { return true; };
    if ctx.in_func && ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, fn_n).is_some() { return true; }
    if ctx.module_deps.fn_deps.contains_key(fn_n)
    {
        if args.iter().any(|a| expr_exposes_name(a, dname)) || keywords.iter().any(|(_, v)| expr_exposes_name(v, dname)) { return true; }
        return dep_reaches_dict_mut_or_name(fn_n, dname, ctx);
    }
    if let Some(sym) = ctx.scopes.lookup(ctx.scope, fn_n)
    {
        if let TType::Type(inner) = resolve_type(&sym.ty, &ctx.type_env)
        {
            if let TType::Class(cls) = resolve_type(&inner, &ctx.type_env)
            {
                for hook in ["__init__", "__post_init__"] { if let Some(k) = find_dep_key(&format!("{}.{hook}", cls.name), &ctx.module_deps) { if dep_reaches_dict_mut_or_name(&k, dname, ctx) { return true; } } }
                return !crate::analysis::_order_extra::is_fully_local_class(&cls.name, &ctx.module_deps);
            }
        }
    }
    true
}

pub(crate) fn push_expr_children<'a>(cur: &'a Expr, stack: &mut Vec<&'a Expr>)
{
    match &cur.kind
    {
        ExprKind::Call { func, args, keywords } => { stack.push(func); stack.extend(args.iter()); for (_, v) in keywords { stack.push(v); } }
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => stack.extend(values.iter()),
        ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
        ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
        ExprKind::Unary { operand, .. } | ExprKind::NamedExpr { value: operand, .. } | ExprKind::Starred(operand)
        | ExprKind::Await(operand) | ExprKind::Attribute { value: operand, .. } => stack.push(operand),
        ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
        ExprKind::Subscript { value, slice } => { stack.push(value); match slice.as_ref() { SubscriptSlice::Index(i) => stack.push(i), SubscriptSlice::Slice { lower, upper, step } => stack.extend([lower, upper, step].into_iter().flatten().map(Box::as_ref)) } }
        ExprKind::Dict(es) => for (k, v) in es { if let Some(ke) = k { stack.push(ke); } stack.push(v); },
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: e, .. } = p { stack.push(e); } },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } => { stack.push(elt); for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); } }
        ExprKind::DictComp { key, value, generators } => { stack.push(key); stack.push(value); for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); } }
        _ => {}
    }
}

pub(crate) fn target_has_subscript(t: &Expr) -> bool
{
    match &t.kind { ExprKind::Subscript { .. } => true, ExprKind::Tuple(es) | ExprKind::List(es) => es.iter().any(target_has_subscript), ExprKind::Starred(i) => target_has_subscript(i), _ => false }
}

const PURE_STDLIB: &[&str] = &[
    "typing", "typing_extensions", "dataclasses", "collections.abc", "math", "re", "json",
    "datetime", "pathlib", "functools", "sys", "os", "__future__",
];

pub(super) fn has_ext_types(stmts: &[Stmt]) -> bool
{
    stmts.iter().any(|s| match &s.kind
    {
        StmtKind::InterfaceDef { .. } => true,
        StmtKind::Import { names } => names.iter().any(|(m, _)| !PURE_STDLIB.contains(&m.as_str())),
        StmtKind::ImportFrom { module, level, .. } => *level > 0 || !PURE_STDLIB.contains(&module.as_str()),
        StmtKind::If { body, orelse, .. } => has_ext_types(body) || has_ext_types(orelse),
        _ => false,
    })
}

pub(super) fn dep_reaches_any(start: &str, deps: &ModuleDeps, hit: &impl Fn(&str) -> bool) -> bool
{
    let (mut vis, mut q) = (HashSet::new(), VecDeque::from([start.to_string()]));
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        if hit(&cur) { return true; }
        if let Some(ds) = deps.fn_deps.get(&cur)
        {
            for d in ds { if let Some(k) = find_dep_key(d, deps) { q.push_back(k); } if let Some(ik) = find_dep_key(&format!("{d}.__init__"), deps) { q.push_back(ik); } }
        }
    }
    false
}

fn is_safe_type_node(t: &TypeNode, deps: &ModuleDeps) -> bool
{
    match t
    {
        TypeNode::Named { name, .. } => matches!(name.as_str(), "int" | "float" | "str" | "bytes" | "bool" | "None" | "list" | "dict" | "set" | "tuple" | "range") || is_fully_local_class(name, deps),
        TypeNode::Literal { .. } | TypeNode::EmptyTuple { .. } | TypeNode::DictShape { .. } => true,
        TypeNode::Union { members, .. } => members.iter().all(|x| is_safe_type_node(x, deps)),
        _ => false,
    }
}

pub(super) fn is_safe_operand(e: &Expr, safe_locals: &HashSet<String>) -> bool
{
    matches!(&e.kind, ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::RawPyStr(_) | ExprKind::Bytes(_) | ExprKind::NoneLit | ExprKind::List(_) | ExprKind::Dict(_) | ExprKind::Set(_) | ExprKind::Tuple(_))
        || matches!(&e.kind, ExprKind::Name(n) if safe_locals.contains(n))
}

pub(super) fn collect_safe_locals(params: &[ParamNode], body: &[Stmt], deps: &ModuleDeps) -> HashSet<String>
{
    let mut out = HashSet::new();
    for p in params { if p.type_ann.as_ref().is_some_and(|t| is_safe_type_node(t, deps)) { out.insert(p.name.clone()); } }
    for s in body { if let StmtKind::VarDecl { name, type_ann, value, .. } = &s.kind { if type_ann.as_ref().is_some_and(|t| is_safe_type_node(t, deps)) || (type_ann.is_none() && value.as_ref().is_some_and(|v| is_safe_operand(v, &out))) { out.insert(name.clone()); } } }
    out
}

pub(super) fn is_safe_dict_builtin(n: &str) -> bool
{
    EXCEPTION_NAMES.contains(&n) || matches!(n, "print" | "len" | "str" | "repr" | "int" | "float" | "bool" | "bytes"
        | "abs" | "round" | "ord" | "chr" | "id" | "hash" | "isinstance" | "issubclass" | "callable"
        | "iter" | "reversed" | "enumerate" | "zip" | "range" | "pow" | "divmod" | "type")
}
