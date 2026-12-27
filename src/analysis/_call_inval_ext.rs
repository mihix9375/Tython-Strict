//! Unified key-preservation checks, `@property`/dunder invalidation, and expr/stmt fact invalidation (`#251`, `#252`).

use std::collections::HashSet;

use crate::analysis::_closure_inval::{apply_gl_inval_on_facts, invalidate_call_vars_on_facts};
use crate::analysis::_dict_mutators::{call_may_mutate_dict, dep_reaches_dict_mut_or_name, push_expr_children, target_has_subscript};
use crate::analysis::_flow_merge::walk_expr_mutations;
use crate::analysis::_implicit_inval::is_eager_builtin_iter_arg;
use crate::analysis::_order_check::find_dep_key;
use crate::analysis::_order_extra::is_fully_local_class;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::narrowing::{drop_var_facts, NarrowFacts};
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{Primitive, TType};

fn dep_may_mutate_any(start: &str, ctx: &CheckContext) -> bool { dep_reaches_dict_mut_or_name(start, "", ctx) || ctx.module_deps.fn_global_writes.contains_key(start) || ctx.module_deps.fn_opaque_callers.contains(start) }

fn type_has_mut_dunder(t: &TType, dunders: &[&str], ctx: &CheckContext) -> bool
{
    match resolve_type(t, &ctx.type_env)
    {
        TType::Class(c) => { let b = collect_class_bundle(&TType::Class(c.clone()), &ctx.type_env); dunders.iter().any(|d| b.methods.contains_key(*d) && find_dep_key(&format!("{}.{d}", c.name), &ctx.module_deps).map_or(!is_fully_local_class(&c.name, &ctx.module_deps), |k| dep_may_mutate_any(&k, ctx))) }
        TType::Interface(_) => true,
        TType::Union(ms) => ms.iter().any(|m| type_has_mut_dunder(m, dunders, ctx)),
        _ => false,
    }
}

fn nested_mut_dunder(t: &TType, dunders: &[&str], ctx: &CheckContext, depth: usize) -> bool
{
    if depth > 16 { return false; }
    match resolve_type(t, &ctx.type_env)
    {
        TType::Class(_) | TType::Interface(_) => type_has_mut_dunder(t, dunders, ctx),
        TType::Union(ms) => ms.iter().any(|m| nested_mut_dunder(m, dunders, ctx, depth + 1)),
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::DictView(e) => nested_mut_dunder(&e, dunders, ctx, depth + 1),
        TType::Tuple { elems, .. } => elems.iter().any(|e| nested_mut_dunder(e, dunders, ctx, depth + 1)),
        TType::Dict(k, v) => nested_mut_dunder(&k, dunders, ctx, depth + 1) || nested_mut_dunder(&v, dunders, ctx, depth + 1),
        TType::Mapping(kv) => nested_mut_dunder(&kv.0, dunders, ctx, depth + 1) || nested_mut_dunder(&kv.1, dunders, ctx, depth + 1),
        TType::TypedDict(s) => s.fields.iter().any(|f| nested_mut_dunder(&f.ty, dunders, ctx, depth + 1)),
        _ => false,
    }
}

fn elem_has_mut_dunder(a: &Expr, dunders: &[&str], ctx: &CheckContext) -> bool
{
    if let ExprKind::Call { func, args, keywords } = &a.kind { if keywords.is_empty() && matches!(&func.kind, ExprKind::Name(n) if matches!(n.as_str(), "reversed" | "enumerate" | "zip" | "iter")) { return args.iter().any(|ia| elem_has_mut_dunder(ia, dunders, ctx)); } }
    let Some(t) = ctx.expr_types.get(&a.id) else { return false; };
    match resolve_type(t, &ctx.type_env) { TType::List(e) | TType::Set(e) | TType::Sequence(e) => nested_mut_dunder(&e, dunders, ctx, 0), TType::Tuple { elems, .. } => elems.iter().any(|e| nested_mut_dunder(e, dunders, ctx, 0)), TType::Dict(k, _) => nested_mut_dunder(&k, dunders, ctx, 0), _ => false }
}

fn arg_has_mutating_dunder(a: &Expr, dunders: &[&str], ctx: &CheckContext) -> bool { ctx.expr_types.get(&a.id).is_some_and(|t| nested_mut_dunder(t, dunders, ctx, 0)) }

/// Return `true` only if calling `func(*args, **keywords)` cannot remove dict keys or mutate globals/nonlocals (`#106`, `#251`, `#255`).
pub(crate) fn is_key_preserving_call(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &CheckContext) -> bool
{
    match &func.kind
    {
        ExprKind::Name(n) if ctx.scopes.lookup(ctx.scope, n).is_none() =>
        {
            if EXCEPTION_NAMES.contains(&n.as_str()) { return true; }
            if matches!(n.as_str(), "any" | "all" | "list" | "tuple" | "set" | "dict" | "sorted" | "min" | "max" | "sum")
            {
                let ds: &[&str] = match n.as_str() { "sum" => &["__add__", "__radd__"], "sorted" | "min" | "max" => &["__lt__", "__le__"], "any" | "all" => &["__bool__", "__len__"], "set" | "dict" => &["__hash__", "__eq__"], _ => &[] };
                return keywords.is_empty() && args.iter().all(|a| is_eager_builtin_iter_arg(a, ctx) && (ds.is_empty() || !elem_has_mut_dunder(a, ds, ctx)));
            }
            match n.as_str()
            {
                "print" | "str" | "repr" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__str__", "__repr__"], ctx)),
                "len" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__len__"], ctx)),
                "bool" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__bool__", "__len__"], ctx)),
                "hash" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__hash__"], ctx)),
                "abs" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__abs__"], ctx)),
                "reversed" | "iter" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__reversed__", "__iter__"], ctx)),
                "int" | "float" | "bytes" | "round" | "ord" | "chr" | "id" | "isinstance"
                | "issubclass" | "callable" | "enumerate" | "zip" | "range"
                | "pow" | "divmod" | "input" | "type" => true,
                _ => false,
            }
        }
        ExprKind::Attribute { value, attr } =>
        {
            let Some(rt) = ctx.expr_types.get(&value.id) else { return false; };
            match resolve_type(rt, &ctx.type_env)
            {
                TType::Primitive(Primitive::Str) => attr != "format" || args.iter().chain(keywords.iter().map(|(_, v)| v)).all(|a| !arg_has_mutating_dunder(a, &["__format__", "__str__", "__repr__"], ctx)),
                TType::Primitive(Primitive::Bytes) | TType::Range => true,
                TType::Tuple { .. } => !matches!(attr.as_str(), "index" | "count") || (!elem_has_mut_dunder(value, &["__eq__"], ctx) && args.iter().all(|a| !arg_has_mutating_dunder(a, &["__eq__"], ctx))),
                TType::Set(_) => match attr.as_str() { "add" | "remove" | "discard" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__hash__", "__eq__"], ctx)), "union" | "intersection" | "difference" | "symmetric_difference" | "issubset" | "issuperset" | "isdisjoint" => !elem_has_mut_dunder(value, &["__hash__", "__eq__"], ctx) && args.iter().all(|a| !elem_has_mut_dunder(a, &["__hash__", "__eq__"], ctx)), _ => true },
                TType::List(_) => (attr != "sort" || keywords.is_empty()) && (!matches!(attr.as_str(), "index" | "count" | "remove") || (!elem_has_mut_dunder(value, &["__eq__"], ctx) && args.iter().all(|a| !arg_has_mutating_dunder(a, &["__eq__"], ctx)))),
                TType::Dict(_, _) | TType::TypedDict(_) => match attr.as_str() { "get" => args.first().is_none_or(|a| !arg_has_mutating_dunder(a, &["__hash__", "__eq__"], ctx)), "update" => args.iter().all(|a| !arg_has_mutating_dunder(a, &["__hash__", "__eq__"], ctx)), "keys" | "values" | "items" | "copy" => true, _ => false },
                TType::Module(m) => matches!(m.name.as_str(), "math" | "re" | "json" | "datetime"),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Invalidate `facts` for accessing a `@property`, `__enter__`, or `__exit__` member on `recv_t`.
pub(crate) fn invalidate_member_on_facts(recv_t: &TType, attr: &str, facts: &mut NarrowFacts, ctx: &CheckContext) -> Vec<String>
{
    match resolve_type(recv_t, &ctx.type_env)
    {
        TType::Union(ms) => ms.iter().flat_map(|m| invalidate_member_on_facts(m, attr, facts, ctx)).collect(),
        TType::Class(c) => match find_dep_key(&format!("{}.{attr}", c.name), &ctx.module_deps)
        {
            Some(k) => { facts.dict_keys.retain(|d, _| !dep_reaches_dict_mut_or_name(&k, d, ctx)); facts.excluded_int.clear(); apply_gl_inval_on_facts(&[k], false, &mut facts.var_types, ctx) }
            None if is_fully_local_class(&c.name, &ctx.module_deps) => Vec::new(),
            None => { facts.dict_keys.clear(); facts.excluded_int.clear(); apply_gl_inval_on_facts(&[], true, &mut facts.var_types, ctx) }
        },
        TType::Interface(_) => { facts.dict_keys.clear(); facts.excluded_int.clear(); apply_gl_inval_on_facts(&[], true, &mut facts.var_types, ctx) }
        _ => Vec::new(),
    }
}

/// Apply property/dunder invalidation directly onto `ctx.facts` (`#251`, `#252`).
pub(crate) fn invalidate_property_access(recv_t: &TType, attr: &str, ctx: &mut CheckContext)
{
    let mut facts = std::mem::take(&mut ctx.facts);
    let dropped = invalidate_member_on_facts(recv_t, attr, &mut facts, ctx);
    ctx.facts = facts;
    for v in dropped { ctx.record_loop_write(&v); }
}

/// Invalidate `ctx_t`'s `__enter__` / `__exit__` only if user-defined or interface (`with` helper).
pub(crate) fn invalidate_cm_hook(recv_t: &TType, hook: &str, facts: &mut NarrowFacts, ctx: &CheckContext)
{
    match resolve_type(recv_t, &ctx.type_env)
    {
        TType::Class(c) if find_dep_key(&format!("{}.{hook}", c.name), &ctx.module_deps).is_some() =>
            { invalidate_member_on_facts(&TType::Class(c), hook, facts, ctx); }
        TType::Interface(_) => { invalidate_member_on_facts(recv_t, hook, facts, ctx); }
        TType::Union(ms) => for m in ms { invalidate_cm_hook(&m, hook, facts, ctx); },
        _ => {}
    }
}

/// Invalidate `facts` for all mutations, calls, and `@property` accesses inside `root` (`#251`, `#252`).
pub(crate) fn invalidate_expr_facts(root: &Expr, facts: &mut NarrowFacts, ctx: &CheckContext)
{
    let (mut vars, mut dicts) = (HashSet::new(), HashSet::new());
    walk_expr_mutations(root, &mut vars, &mut dicts, true);
    for v in &vars { *facts = drop_var_facts(facts, v); }
    for d in &dicts { facts.dict_keys.remove(d); }
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Call { func, args, keywords } if !is_key_preserving_call(func, args, keywords, ctx) =>
            {
                facts.dict_keys.retain(|d, _| !call_may_mutate_dict(func, args, keywords, d, ctx));
                invalidate_call_vars_on_facts(func, args, keywords, &mut facts.var_types, ctx);
            }
            ExprKind::Attribute { value, attr } => if let Some(rt) = ctx.expr_types.get(&value.id)
            {
                let res = resolve_type(rt, &ctx.type_env);
                if matches!(res, TType::Class(_) | TType::Interface(_)) && collect_class_bundle(&res, &ctx.type_env).properties.contains_key(attr)
                {
                    invalidate_member_on_facts(&res, attr, facts, ctx);
                }
            },
            _ => crate::analysis::_implicit_inval::invalidate_implicit_expr_op(cur, facts, ctx),
        }
        push_expr_children(cur, &mut stack);
    }
}

/// Invalidate `facts` for all calls/properties/subscript-dels inside `stmts` (for `try`/`with`).
pub(crate) fn invalidate_stmt_facts(stmts: &[Stmt], facts: &mut NarrowFacts, ctx: &CheckContext)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target, value, .. } => { invalidate_expr_facts(target, facts, ctx); invalidate_expr_facts(value, facts, ctx); }
            StmtKind::AssignChain { targets, value } => { for t in targets { invalidate_expr_facts(t, facts, ctx); } invalidate_expr_facts(value, facts, ctx); }
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => invalidate_expr_facts(v, facts, ctx),
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } => { invalidate_expr_facts(test, facts, ctx); invalidate_stmt_facts(body, facts, ctx); invalidate_stmt_facts(orelse, facts, ctx); }
            StmtKind::For { iter_expr, body, orelse, .. } => { invalidate_expr_facts(iter_expr, facts, ctx); invalidate_stmt_facts(body, facts, ctx); invalidate_stmt_facts(orelse, facts, ctx); }
            StmtKind::With { items, body, .. } => { for it in items { invalidate_expr_facts(&it.context, facts, ctx); } invalidate_stmt_facts(body, facts, ctx); }
            StmtKind::Try { body, handlers, orelse, finalbody } => { invalidate_stmt_facts(body, facts, ctx); invalidate_stmt_facts(orelse, facts, ctx); invalidate_stmt_facts(finalbody, facts, ctx); for h in handlers { invalidate_stmt_facts(&h.body, facts, ctx); } }
            StmtKind::Match { subject, cases } => { invalidate_expr_facts(subject, facts, ctx); for c in cases { if let Some(g) = &c.guard { invalidate_expr_facts(g, facts, ctx); } invalidate_stmt_facts(&c.body, facts, ctx); } }
            StmtKind::Assert { test, msg } => { invalidate_expr_facts(test, facts, ctx); if let Some(m) = msg { invalidate_expr_facts(m, facts, ctx); } }
            StmtKind::Raise { exc, cause } => for e in [exc, cause].into_iter().flatten() { invalidate_expr_facts(e, facts, ctx); },
            StmtKind::Del { targets } => for t in targets { if target_has_subscript(t) { facts.dict_keys.clear(); } if let ExprKind::Subscript { value, slice } = &t.kind { if let Some(vt) = ctx.expr_types.get(&value.id) { crate::analysis::_implicit_inval::invalidate_dunders_on_facts(vt, &["__delitem__"], facts, ctx); } if let crate::syntax::ast::SubscriptSlice::Index(i) = slice.as_ref() { if let Some(it) = ctx.expr_types.get(&i.id) { crate::analysis::_implicit_inval::invalidate_nested_dunders_on_facts(it, &["__hash__", "__eq__"], facts, ctx, 0); } } } invalidate_expr_facts(t, facts, ctx); },
            StmtKind::FuncDef { params, decorators, .. } => { for p in params { if let Some(d) = &p.default { invalidate_expr_facts(d, facts, ctx); } } for d in decorators { invalidate_expr_facts(d, facts, ctx); if !matches!(&d.kind, ExprKind::Name(n) if crate::analysis::builtins::BUILTIN_DECORATORS.contains(&n.as_str())) { facts.dict_keys.retain(|dk, _| !call_may_mutate_dict(d, &[], &[], dk, ctx)); invalidate_call_vars_on_facts(d, &[], &[], &mut facts.var_types, ctx); } } }
            StmtKind::ClassDef { bases, body, decorators, .. } => { for b in bases { invalidate_expr_facts(b, facts, ctx); } for d in decorators { invalidate_expr_facts(d, facts, ctx); if !matches!(&d.kind, ExprKind::Name(n) if crate::analysis::builtins::BUILTIN_DECORATORS.contains(&n.as_str())) { facts.dict_keys.retain(|dk, _| !call_may_mutate_dict(d, &[], &[], dk, ctx)); invalidate_call_vars_on_facts(d, &[], &[], &mut facts.var_types, ctx); } } invalidate_stmt_facts(body, facts, ctx); }
            _ => {}
        }
    }
}
