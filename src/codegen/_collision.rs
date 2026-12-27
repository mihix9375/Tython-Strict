//! Top-level user collision scanner for generated typing/runtime imports (#47).

use std::collections::BTreeSet;

use crate::syntax::ast::{ExprKind, ModuleNode, Stmt, StmtKind};

const GENERATED_SYMS: &[&str] = &[
    "Final", "Literal", "NotRequired", "Protocol", "TypedDict", "Never",
    "Callable", "dataclass", "Awaitable", "Iterable", "Iterator", "Any",
    "ClassVar", "Self",
];

/// Collect top-level user bindings that collide with compiler-generated imports (#47).
pub(super) fn collect_user_collisions(module: &ModuleNode) -> BTreeSet<String>
{
    let mut cols = BTreeSet::new();
    for stmt in &module.body { scan_top_stmt(stmt, &mut cols); }
    cols
}

fn record_if_gen(name: &str, cols: &mut BTreeSet<String>)
{
    if GENERATED_SYMS.contains(&name) { cols.insert(name.to_string()); }
}

fn scan_top_stmt(stmt: &Stmt, cols: &mut BTreeSet<String>)
{
    match &stmt.kind
    {
        StmtKind::VarDecl { name, .. }
        | StmtKind::FuncDef { name, .. }
        | StmtKind::ClassDef { name, .. }
        | StmtKind::InterfaceDef { name, .. }
        | StmtKind::TypeAlias { name, .. } => record_if_gen(name, cols),
        StmtKind::Assign { target, .. } =>
        {
            if let ExprKind::Name(n) = &target.kind { record_if_gen(n, cols); }
        }
        StmtKind::AssignChain { targets, .. } =>
        {
            for t in targets { if let ExprKind::Name(n) = &t.kind { record_if_gen(n, cols); } }
        }
        StmtKind::Import { names } =>
        {
            for (n, alias) in names
            {
                let bound = alias.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n));
                record_if_gen(bound, cols);
            }
        }
        StmtKind::ImportFrom { module, names, level } =>
        {
            for (n, alias) in names
            {
                if n == "*" { continue; }
                let bound = alias.as_deref().unwrap_or(n.as_str());
                let is_canonical = *level == 0 && alias.is_none() && (
                    (module == "typing" && matches!(
                        n.as_str(),
                        "Final" | "Literal" | "NotRequired" | "Protocol" | "TypedDict" | "Never"
                            | "Any" | "ClassVar" | "Self" | "Callable" | "Awaitable"
                            | "Iterable" | "Iterator"
                    ))
                    || (module == "collections.abc" && matches!(
                        n.as_str(), "Callable" | "Awaitable" | "Iterable" | "Iterator"
                    ))
                    || (module == "dataclasses" && n == "dataclass")
                );
                if !is_canonical { record_if_gen(bound, cols); }
            }
        }
        _ => {}
    }
}

/// Collect all type/class/alias/import names bound anywhere in `module`, plus whether `import *` appears.
pub(super) fn collect_in_scope_names(module: &ModuleNode) -> (BTreeSet<String>, bool)
{
    let mut names: BTreeSet<String> = ["object", "Exception", "BaseException"].into_iter().map(str::to_string).collect();
    names.extend(crate::analysis::builtins::EXCEPTION_NAMES.iter().map(|s| (*s).to_string()));
    let mut has_star = false;
    scan_scope_stmts(&module.body, &mut names, &mut has_star);
    (names, has_star)
}

fn scan_scope_stmts(stmts: &[Stmt], out: &mut BTreeSet<String>, has_star: &mut bool)
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::ClassDef { name, body, .. } => { out.insert(name.clone()); scan_scope_stmts(body, out, has_star); }
            StmtKind::InterfaceDef { name, .. } | StmtKind::TypeAlias { name, .. } => { out.insert(name.clone()); }
            StmtKind::Import { names } => for (n, al) in names
            {
                let b = al.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n));
                out.insert(b.to_string());
            },
            StmtKind::ImportFrom { names, .. } => for (n, al) in names
            {
                if n == "*" { *has_star = true; } else { out.insert(al.as_deref().unwrap_or(n).to_string()); }
            },
            StmtKind::FuncDef { body, .. } | StmtKind::With { body, .. } => scan_scope_stmts(body, out, has_star),
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
                { scan_scope_stmts(body, out, has_star); scan_scope_stmts(orelse, out, has_star); }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                scan_scope_stmts(body, out, has_star); scan_scope_stmts(orelse, out, has_star); scan_scope_stmts(finalbody, out, has_star);
                for h in handlers { scan_scope_stmts(&h.body, out, has_star); }
            }
            StmtKind::Match { cases, .. } => for c in cases { scan_scope_stmts(&c.body, out, has_star); },
            _ => {}
        }
    }
}
