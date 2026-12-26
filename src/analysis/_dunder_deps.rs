//! Implicit dunder dependency edges and two-pass dict/global mutation analysis (`#257`).

use std::collections::{HashMap, HashSet};

use crate::analysis::_assign_sub::aug_binop;
use crate::analysis::_dict_mutators::{collect_safe_locals, dep_reaches_any, has_ext_types, is_safe_dict_builtin, is_safe_operand, push_expr_children, target_has_subscript};
use crate::analysis::_dunder_ops::binop_dunders;
use crate::analysis::_order_check::ModuleDeps;
use crate::analysis::builtins::BUILTIN_DECORATORS;
use crate::syntax::ast::{CmpOp, Expr, ExprKind, FStringPart, ModuleNode, ParamNode, Stmt, StmtKind, UnaryOp};

const ALL_DUNDERS: &[&str] = &[
    "__add__", "__radd__", "__sub__", "__rsub__", "__mul__", "__rmul__", "__truediv__", "__rtruediv__",
    "__floordiv__", "__rfloordiv__", "__mod__", "__rmod__", "__pow__", "__rpow__", "__matmul__", "__rmatmul__",
    "__and__", "__rand__", "__or__", "__ror__", "__xor__", "__rxor__", "__lshift__", "__rlshift__",
    "__rshift__", "__rrshift__", "__neg__", "__pos__", "__invert__", "__bool__", "__len__",
    "__lt__", "__le__", "__gt__", "__ge__", "__eq__", "__ne__", "__contains__", "__getitem__",
    "__format__", "__str__", "__repr__", "__abs__", "__hash__", "__iter__", "__next__", "__reversed__",
    "__enter__", "__exit__", "__aiter__", "__anext__", "__aenter__", "__aexit__",
];

fn visit_expr_dunders(e: &Expr, locals: &HashSet<String>, mut hit: impl FnMut(&Expr, &[&str]) -> bool) -> bool
{
    match &e.kind
    {
        ExprKind::Binary { op, left, right } => binop_dunders(*op).is_some_and(|(f, r)| hit(left, &[f]) || hit(right, &[r])),
        ExprKind::Unary { op, operand } => hit(operand, match op { UnaryOp::Neg => &["__neg__"], UnaryOp::Pos => &["__pos__"], UnaryOp::BitNot => &["__invert__"], UnaryOp::Not => &["__bool__", "__len__"] }),
        ExprKind::Compare { left, ops, comparators } =>
        {
            let mut prev = left.as_ref();
            for (op, comp) in ops.iter().zip(comparators.iter())
            {
                let stop = match op
                {
                    CmpOp::Lt => hit(prev, &["__lt__"]) || hit(comp, &["__gt__"]), CmpOp::LtE => hit(prev, &["__le__"]) || hit(comp, &["__ge__"]),
                    CmpOp::Gt => hit(prev, &["__gt__"]) || hit(comp, &["__lt__"]), CmpOp::GtE => hit(prev, &["__ge__"]) || hit(comp, &["__le__"]),
                    CmpOp::Eq => hit(prev, &["__eq__"]) || hit(comp, &["__eq__"]), CmpOp::NotEq => hit(prev, &["__ne__", "__eq__"]) || hit(comp, &["__ne__", "__eq__"]),
                    CmpOp::In | CmpOp::NotIn => hit(comp, &["__contains__", "__iter__"]), _ => false,
                };
                if stop { return true; }
                prev = comp;
            }
            false
        }
        ExprKind::Subscript { value, .. } => hit(value, &["__getitem__"]),
        ExprKind::FString { parts } => parts.iter().any(|p| matches!(p, FStringPart::Interp { expr: sub, .. } if hit(sub, &["__format__", "__str__", "__repr__"]))),
        ExprKind::BoolOp { values, .. } => values.iter().take(values.len().saturating_sub(1)).any(|v| hit(v, &["__bool__", "__len__"])),
        ExprKind::IfExp { test, .. } => hit(test, &["__bool__", "__len__"]),
        ExprKind::Call { func, args, .. } => matches!(&func.kind, ExprKind::Name(n) if !locals.contains(n) && {
            let ds: &[&str] = match n.as_str() { "print" | "str" | "repr" => &["__str__", "__repr__"], "len" => &["__len__"], "bool" => &["__bool__", "__len__"], "abs" => &["__abs__"], "hash" => &["__hash__"], "iter" | "reversed" => &["__iter__", "__reversed__"], "next" => &["__next__"], _ => &[] };
            !ds.is_empty() && args.iter().any(|a| hit(a, ds))
        }),
        _ => false,
    }
}

fn class_of_expr<'a>(e: &'a Expr, top: &'a HashSet<String>, cls_ctx: Option<&'a str>, pc: &'a HashMap<String, String>) -> Option<&'a str>
{
    match &e.kind
    {
        ExprKind::Name(n) if n == "self" => cls_ctx,
        ExprKind::Name(n) => pc.get(n).map(String::as_str).filter(|c| top.contains(*c)),
        ExprKind::Call { func, .. } => match &func.kind { ExprKind::Name(cn) if top.contains(cn) => Some(cn.as_str()), _ => None },
        _ => None,
    }
}

fn add_hooks(e: &Expr, ds: &[&str], top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    if let Some(cn) = class_of_expr(e, top, cls_ctx, pc) { for d in ds { out.insert(format!("{cn}.{d}")); } }
}

pub(super) fn record_truthy_hooks(e: &Expr, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>) { add_hooks(e, &["__bool__", "__len__"], top, cls_ctx, pc, out); }
pub(super) fn record_iter_hooks(e: &Expr, is_async: bool, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>) { add_hooks(e, if is_async { &["__aiter__", "__anext__"] } else { &["__iter__", "__next__"] }, top, cls_ctx, pc, out); }
pub(super) fn record_cm_hooks(e: &Expr, is_async: bool, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>) { add_hooks(e, if is_async { &["__aenter__", "__aexit__"] } else { &["__enter__", "__exit__"] }, top, cls_ctx, pc, out); }
pub(super) fn record_aug_dunder_refs(target: &Expr, op: &str, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    if let Some((fwd, _)) = aug_binop(op).and_then(binop_dunders) { let ip = format!("__i{}", &fwd[2..]); add_hooks(target, &[ip.as_str(), fwd], top, cls_ctx, pc, out); }
}
pub(super) fn record_expr_dunder_refs(e: &Expr, locals: &HashSet<String>, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    visit_expr_dunders(e, locals, |sub, ds| { add_hooks(sub, ds, top, cls_ctx, pc, out); false });
}

struct MutScan<'a> { locals: &'a HashSet<String>, deps: &'a ModuleDeps, cls_meths: &'a HashSet<String>, check_dict: bool, dunders: &'a HashSet<String>, safe_locals: &'a HashSet<String> }

fn expr_may_mut(root: &Expr, sc: &MutScan<'_>) -> bool
{
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        if let ExprKind::Call { func, .. } = &cur.kind
        {
            let safe = match &func.kind
            {
                ExprKind::Name(n) => !sc.locals.contains(n) && (sc.deps.fn_deps.contains_key(n) || is_safe_dict_builtin(n)),
                ExprKind::Attribute { attr, .. } => (!sc.check_dict && matches!(attr.as_str(), "pop" | "clear" | "popitem")) || (!matches!(attr.as_str(), "pop" | "clear" | "popitem") && !sc.cls_meths.contains(attr.as_str())
                    && matches!(attr.as_str(), "startswith" | "endswith" | "strip" | "lstrip" | "rstrip" | "lower" | "upper" | "split" | "rsplit" | "splitlines" | "join" | "replace" | "find" | "rfind" | "isdigit" | "isalpha" | "isalnum" | "isspace" | "islower" | "isupper" | "encode" | "decode")),
                _ => false,
            };
            if !safe { return true; }
        }
        if !sc.dunders.is_empty() && visit_expr_dunders(cur, sc.locals, |sub, ds| !is_safe_operand(sub, sc.safe_locals) && ds.iter().any(|d| sc.dunders.contains(*d))) { return true; }
        push_expr_children(cur, &mut stack);
    }
    false
}

fn stmts_may_mut(stmts: &[Stmt], sc: &MutScan<'_>) -> bool
{
    let bad = |e: &Expr, ds: &[&str]| !sc.dunders.is_empty() && !is_safe_operand(e, sc.safe_locals) && ds.iter().any(|d| sc.dunders.contains(*d));
    stmts.iter().any(|s| match &s.kind
    {
        StmtKind::Assign { target, value, .. } => expr_may_mut(target, sc) || expr_may_mut(value, sc),
        StmtKind::AssignChain { targets, value } => targets.iter().any(|t| expr_may_mut(t, sc)) || expr_may_mut(value, sc),
        StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => expr_may_mut(v, sc),
        StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } => bad(test, &["__bool__", "__len__"]) || expr_may_mut(test, sc) || stmts_may_mut(body, sc) || stmts_may_mut(orelse, sc),
        StmtKind::For { iter_expr, body, orelse, is_async, .. } => bad(iter_expr, if *is_async { &["__aiter__", "__anext__"] } else { &["__iter__", "__next__"] }) || expr_may_mut(iter_expr, sc) || stmts_may_mut(body, sc) || stmts_may_mut(orelse, sc),
        StmtKind::With { items, body, is_async } => items.iter().any(|it| bad(&it.context, if *is_async { &["__aenter__", "__aexit__"] } else { &["__enter__", "__exit__"] }) || expr_may_mut(&it.context, sc)) || stmts_may_mut(body, sc),
        StmtKind::Try { body, handlers, orelse, finalbody } => stmts_may_mut(body, sc) || stmts_may_mut(orelse, sc) || stmts_may_mut(finalbody, sc) || handlers.iter().any(|h| stmts_may_mut(&h.body, sc)),
        StmtKind::Match { subject, cases } => expr_may_mut(subject, sc) || cases.iter().any(|c| c.guard.as_ref().is_some_and(|g| expr_may_mut(g, sc)) || stmts_may_mut(&c.body, sc)),
        StmtKind::Assert { test, msg } => bad(test, &["__bool__", "__len__"]) || expr_may_mut(test, sc) || msg.as_ref().is_some_and(|m| expr_may_mut(m, sc)),
        StmtKind::Raise { exc, cause } => [exc, cause].into_iter().flatten().any(|e| expr_may_mut(e, sc)),
        StmtKind::Del { targets } => targets.iter().any(|t| (sc.check_dict && target_has_subscript(t)) || expr_may_mut(t, sc)),
        StmtKind::FuncDef { params, decorators, .. } => params.iter().any(|p| p.default.as_ref().is_some_and(|d| expr_may_mut(d, sc))) || decorators.iter().any(|d| expr_may_mut(d, sc) || matches!(&d.kind, ExprKind::Name(n) if !BUILTIN_DECORATORS.contains(&n.as_str()) && !sc.deps.fn_deps.contains_key(n))),
        StmtKind::ClassDef { bases, body, decorators, .. } => bases.iter().any(|b| expr_may_mut(b, sc)) || decorators.iter().any(|d| expr_may_mut(d, sc) || matches!(&d.kind, ExprKind::Name(n) if !BUILTIN_DECORATORS.contains(&n.as_str()) && !sc.deps.fn_deps.contains_key(n))) || stmts_may_mut(body, sc),
        _ => false,
    })
}

fn scan_fn_mut(key: &str, params: &[ParamNode], body: &[Stmt], deps: &ModuleDeps, cm: &HashSet<String>, dm_ds: &HashSet<String>, oc_ds: &HashSet<String>, dm: &mut HashSet<String>, oc: &mut HashSet<String>)
{
    let mut locals = crate::analysis::_scope_checks::collect_fn_local_decls(body); locals.extend(params.iter().map(|p| p.name.clone()));
    let sl = if dm_ds.is_empty() && oc_ds.is_empty() { HashSet::new() } else { collect_safe_locals(params, body, deps) };
    if stmts_may_mut(body, &MutScan { locals: &locals, deps, cls_meths: cm, check_dict: true, dunders: dm_ds, safe_locals: &sl }) { dm.insert(key.to_string()); }
    if stmts_may_mut(body, &MutScan { locals: &locals, deps, cls_meths: cm, check_dict: false, dunders: oc_ds, safe_locals: &sl }) { oc.insert(key.to_string()); }
}

fn scan_mut_pass(stmts: &[Stmt], deps: &ModuleDeps, cm: &HashSet<String>, dm_ds: &HashSet<String>, oc_ds: &HashSet<String>, dm: &mut HashSet<String>, oc: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } => scan_fn_mut(name, params, body, deps, cm, dm_ds, oc_ds, dm, oc),
            StmtKind::ClassDef { name: cls, methods, .. } => for m in methods { if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind { scan_fn_mut(&format!("{cls}.{mn}"), params, body, deps, cm, dm_ds, oc_ds, dm, oc); } },
            StmtKind::If { body, orelse, .. } => { scan_mut_pass(body, deps, cm, dm_ds, oc_ds, dm, oc); scan_mut_pass(orelse, deps, cm, dm_ds, oc_ds, dm, oc); }
            _ => {}
        }
    }
}

/// Collect functions/methods that may mutate dict keys or make opaque calls (including indirect dunder calls).
pub(crate) fn collect_fn_dict_mutators(module: &ModuleNode, deps: &ModuleDeps) -> (HashSet<String>, HashSet<String>)
{
    let cm: HashSet<String> = deps.fn_deps.keys().filter_map(|k| k.split_once('.').map(|(_, m)| m.to_string())).collect();
    let (mut dm, mut oc, empty) = (HashSet::new(), HashSet::new(), HashSet::new());
    scan_mut_pass(&module.body, deps, &cm, &empty, &empty, &mut dm, &mut oc);
    let (mut dm_ds, mut oc_ds) = (HashSet::new(), HashSet::new());
    if has_ext_types(&module.body) { for d in ALL_DUNDERS { dm_ds.insert((*d).to_string()); oc_ds.insert((*d).to_string()); } }
    else
    {
        for k in deps.fn_deps.keys()
        {
            if let Some((_, d)) = k.split_once('.') { if ALL_DUNDERS.contains(&d) { if dep_reaches_any(k, deps, &|n| dm.contains(n)) { dm_ds.insert(d.to_string()); } if dep_reaches_any(k, deps, &|n| oc.contains(n) || deps.fn_global_writes.contains_key(n)) { oc_ds.insert(d.to_string()); } } }
        }
    }
    if !dm_ds.is_empty() || !oc_ds.is_empty() { scan_mut_pass(&module.body, deps, &cm, &dm_ds, &oc_ds, &mut dm, &mut oc); }
    (dm, oc)
}
