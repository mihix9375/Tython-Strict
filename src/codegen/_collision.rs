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
