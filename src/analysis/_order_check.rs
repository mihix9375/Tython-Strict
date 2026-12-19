//! Module-level definition order and transitive call-order dependency tracking (`#77`, `#103`, `#135`, `#145`, `#159`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_order_refs::collect_block_refs;
use crate::analysis::_scope_checks::collect_fn_local_decls;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, Stmt, StmtKind};
use crate::syntax::token::Span;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Tracks top-level names (for forward refs `#103`) and transitive call deps (for `#77`, `#135`, `#145`).
#[derive(Debug, Default, Clone)]
pub struct ModuleDeps
{
    pub top_names: HashSet<String>,
    pub fn_deps: HashMap<String, Vec<String>>,
}

fn scan_top_names(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::FuncDef { name, .. } | StmtKind::ClassDef { name, .. }
            | StmtKind::InterfaceDef { name, .. } | StmtKind::TypeAlias { name, .. }
            | StmtKind::VarDecl { name, .. } => { out.insert(name.clone()); }
            StmtKind::Import { names } => for (n, a) in names
            {
                if n != "*" { out.insert(a.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n)).to_string()); }
            },
            StmtKind::ImportFrom { names, .. } => for (n, a) in names
            {
                if n != "*" { out.insert(a.as_deref().unwrap_or(n.as_str()).to_string()); }
            },
            StmtKind::If { body, orelse, .. } => { scan_top_names(body, out); scan_top_names(orelse, out); }
            _ => {}
        }
    }
}

impl ModuleDeps
{
    /// Scan top-level statements and class methods in `module` to collect `top_names` and `fn_deps`.
    pub fn from_module(module: &ModuleNode) -> Self
    {
        let mut out = Self::default();
        scan_top_names(&module.body, &mut out.top_names);
        for stmt in &module.body
        {
            match &stmt.kind
            {
                StmtKind::FuncDef { name, params, body, .. } =>
                {
                    let mut locals = collect_fn_local_decls(body);
                    locals.extend(params.iter().map(|p| p.name.clone()));
                    let mut refs = HashSet::new();
                    collect_block_refs(body, &locals, &out.top_names, None, &mut refs);
                    refs.remove(name);
                    out.fn_deps.insert(name.clone(), refs.into_iter().collect());
                }
                StmtKind::ClassDef { name: cls, methods, .. } =>
                {
                    for m in methods
                    {
                        if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind
                        {
                            let mut locals = collect_fn_local_decls(body);
                            locals.extend(params.iter().map(|p| p.name.clone()));
                            let mut refs = HashSet::new();
                            collect_block_refs(body, &locals, &out.top_names, Some(cls.as_str()), &mut refs);
                            let key = format!("{cls}.{mn}");
                            refs.remove(&key);
                            out.fn_deps.insert(key, refs.into_iter().collect());
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}

fn resolve_entry(func: &Expr, callee_t: &TType, ctx: &CheckContext) -> Option<String>
{
    match &func.kind
    {
        ExprKind::Name(n) =>
        {
            if ctx.module_deps.fn_deps.contains_key(n) { return Some(n.clone()); }
            if let TType::Type(inner) = resolve_type(callee_t, &ctx.type_env)
            {
                if let TType::Class(c) = resolve_type(&inner, &ctx.type_env)
                {
                    let k = format!("{}.__init__", c.name);
                    if ctx.module_deps.fn_deps.contains_key(&k) { return Some(k); }
                }
            }
            None
        }
        ExprKind::Attribute { value, attr } =>
        {
            let rt = ctx.expr_types.get(&value.id)?;
            let res = resolve_type(rt, &ctx.type_env);
            let cls = match res
            {
                TType::Class(c) => c,
                TType::Type(inner) => match resolve_type(&inner, &ctx.type_env) { TType::Class(c) => c, _ => return None },
                _ => return None,
            };
            let k = format!("{}.{attr}", cls.name);
            if ctx.module_deps.fn_deps.contains_key(&k) { return Some(k); }
            cls.bases.iter().find_map(|bn|
            {
                let bk = format!("{bn}.{attr}");
                ctx.module_deps.fn_deps.contains_key(&bk).then_some(bk)
            })
        }
        _ => None,
    }
}

/// Check at top-level call time whether calling `func` transitively hits a not-yet-defined name (`#77`, `#135`, `#145`).
pub(crate) fn check_call_order(func: &Expr, callee_t: &TType, span: Span, ctx: &mut CheckContext)
{
    let Some(entry) = resolve_entry(func, callee_t, ctx) else { return; };
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(entry.clone());
    queue.push_back(entry.clone());
    while let Some(cur) = queue.pop_front()
    {
        let Some(deps) = ctx.module_deps.fn_deps.get(&cur) else { continue; };
        for dep in deps
        {
            if let Some(cls_prefix) = dep.split('.').next().filter(|_| dep.contains('.'))
            {
                if !ctx.runtime_defined.contains(cls_prefix)
                {
                    ctx.span_error(span, "TY202", format!("Function '{entry}' uses '{cls_prefix}' before its definition"));
                    return;
                }
            }
            else if !ctx.runtime_defined.contains(dep)
            {
                ctx.span_error(span, "TY202", format!("Function '{entry}' uses '{dep}' before its definition"));
                return;
            }
            if ctx.module_deps.fn_deps.contains_key(dep) && visited.insert(dep.clone()) { queue.push_back(dep.clone()); }
        }
    }
}
