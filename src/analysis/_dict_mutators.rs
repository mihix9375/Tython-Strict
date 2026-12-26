//! Per-dict key-mutation checks and module-level dict-mutator summary (`#222`, `#251`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_call_inval_ext::is_key_preserving_call;
use crate::analysis::_order_check::find_dep_key;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, ModuleNode, Stmt, StmtKind, SubscriptSlice};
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
                return !ctx.module_deps.top_names.contains(&cls.name);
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

fn collect_mut_in_stmts(stmts: &[Stmt], fn_deps: &HashMap<String, Vec<String>>, cls_meths: &HashSet<String>, dm: &mut HashSet<String>, oc: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let mut locals = crate::analysis::_scope_checks::collect_fn_local_decls(body); locals.extend(params.iter().map(|p| p.name.clone()));
                if stmts_may_mutate_dict(body, &locals, fn_deps, cls_meths, true) { dm.insert(name.clone()); }
                if stmts_may_mutate_dict(body, &locals, fn_deps, cls_meths, false) { oc.insert(name.clone()); }
            }
            StmtKind::ClassDef { name: cls, methods, .. } => for m in methods
            {
                if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind
                {
                    let mut locals = crate::analysis::_scope_checks::collect_fn_local_decls(body); locals.extend(params.iter().map(|p| p.name.clone()));
                    if stmts_may_mutate_dict(body, &locals, fn_deps, cls_meths, true) { dm.insert(format!("{cls}.{mn}")); }
                    if stmts_may_mutate_dict(body, &locals, fn_deps, cls_meths, false) { oc.insert(format!("{cls}.{mn}")); }
                }
            },
            StmtKind::If { body, orelse, .. } => { collect_mut_in_stmts(body, fn_deps, cls_meths, dm, oc); collect_mut_in_stmts(orelse, fn_deps, cls_meths, dm, oc); }
            _ => {}
        }
    }
}

/// Collect functions/methods that may mutate dict keys or make opaque calls (`#251`, `#252`).
pub(crate) fn collect_fn_dict_mutators(module: &ModuleNode, fn_deps: &HashMap<String, Vec<String>>) -> (HashSet<String>, HashSet<String>)
{
    let cls_meths: HashSet<String> = fn_deps.keys().filter_map(|k| k.split_once('.').map(|(_, m)| m.to_string())).collect();
    let (mut dm, mut oc) = (HashSet::new(), HashSet::new());
    collect_mut_in_stmts(&module.body, fn_deps, &cls_meths, &mut dm, &mut oc);
    (dm, oc)
}

pub(crate) fn target_has_subscript(t: &Expr) -> bool
{
    match &t.kind { ExprKind::Subscript { .. } => true, ExprKind::Tuple(es) | ExprKind::List(es) => es.iter().any(target_has_subscript), ExprKind::Starred(i) => target_has_subscript(i), _ => false }
}

fn is_safe_dict_builtin(n: &str) -> bool
{
    EXCEPTION_NAMES.contains(&n) || matches!(n, "print" | "len" | "str" | "repr" | "int" | "float" | "bool" | "bytes"
        | "abs" | "round" | "ord" | "chr" | "id" | "hash" | "isinstance" | "issubclass" | "callable"
        | "iter" | "reversed" | "enumerate" | "zip" | "range" | "pow" | "divmod" | "type")
}

fn stmts_may_mutate_dict(stmts: &[Stmt], locals: &HashSet<String>, fn_deps: &HashMap<String, Vec<String>>, cls_meths: &HashSet<String>, check_dict: bool) -> bool
{
    let ex = |e: &Expr| expr_may_mutate_dict_ast(e, locals, fn_deps, cls_meths, check_dict);
    stmts.iter().any(|s| match &s.kind
    {
        StmtKind::Assign { target, value, .. } => ex(target) || ex(value),
        StmtKind::AssignChain { targets, value } => targets.iter().any(ex) || ex(value),
        StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => ex(v),
        StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } => ex(test) || stmts_may_mutate_dict(body, locals, fn_deps, cls_meths, check_dict) || stmts_may_mutate_dict(orelse, locals, fn_deps, cls_meths, check_dict),
        StmtKind::For { iter_expr, body, orelse, .. } => ex(iter_expr) || stmts_may_mutate_dict(body, locals, fn_deps, cls_meths, check_dict) || stmts_may_mutate_dict(orelse, locals, fn_deps, cls_meths, check_dict),
        StmtKind::With { items, body, .. } => items.iter().any(|it| ex(&it.context)) || stmts_may_mutate_dict(body, locals, fn_deps, cls_meths, check_dict),
        StmtKind::Try { body, handlers, orelse, finalbody } => stmts_may_mutate_dict(body, locals, fn_deps, cls_meths, check_dict) || stmts_may_mutate_dict(orelse, locals, fn_deps, cls_meths, check_dict) || stmts_may_mutate_dict(finalbody, locals, fn_deps, cls_meths, check_dict) || handlers.iter().any(|h| stmts_may_mutate_dict(&h.body, locals, fn_deps, cls_meths, check_dict)),
        StmtKind::Match { subject, cases } => ex(subject) || cases.iter().any(|c| c.guard.as_ref().is_some_and(ex) || stmts_may_mutate_dict(&c.body, locals, fn_deps, cls_meths, check_dict)),
        StmtKind::Assert { test, msg } => ex(test) || msg.as_ref().is_some_and(ex),
        StmtKind::Raise { exc, cause } => [exc, cause].into_iter().flatten().any(ex),
        StmtKind::Del { targets } => targets.iter().any(|t| (check_dict && target_has_subscript(t)) || ex(t)),
        StmtKind::FuncDef { params, decorators, .. } => params.iter().any(|p| p.default.as_ref().is_some_and(ex)) || decorators.iter().any(|d| ex(d) || matches!(&d.kind, ExprKind::Name(n) if !crate::analysis::builtins::BUILTIN_DECORATORS.contains(&n.as_str()) && !fn_deps.contains_key(n))),
        StmtKind::ClassDef { bases, body, decorators, .. } => bases.iter().any(ex) || decorators.iter().any(|d| ex(d) || matches!(&d.kind, ExprKind::Name(n) if !crate::analysis::builtins::BUILTIN_DECORATORS.contains(&n.as_str()) && !fn_deps.contains_key(n))) || stmts_may_mutate_dict(body, locals, fn_deps, cls_meths, check_dict),
        _ => false,
    })
}

fn expr_may_mutate_dict_ast(root: &Expr, locals: &HashSet<String>, fn_deps: &HashMap<String, Vec<String>>, cls_meths: &HashSet<String>, check_dict: bool) -> bool
{
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        if let ExprKind::Call { func, .. } = &cur.kind
        {
            let safe = match &func.kind
            {
                ExprKind::Name(n) => !locals.contains(n) && (fn_deps.contains_key(n) || is_safe_dict_builtin(n)),
                ExprKind::Attribute { attr, .. } => if !check_dict && matches!(attr.as_str(), "pop" | "clear" | "popitem") { true }
                    else { !matches!(attr.as_str(), "pop" | "clear" | "popitem") && !cls_meths.contains(attr.as_str())
                        && matches!(attr.as_str(), "startswith" | "endswith" | "strip" | "lstrip" | "rstrip" | "lower" | "upper" | "split" | "rsplit" | "splitlines" | "join" | "replace" | "find" | "rfind" | "isdigit" | "isalpha" | "isalnum" | "isspace" | "islower" | "isupper" | "encode" | "decode") },
                _ => false,
            };
            if !safe { return true; }
        }
        push_expr_children(cur, &mut stack);
    }
    false
}
