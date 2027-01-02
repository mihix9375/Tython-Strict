//! Function scope scanner for automatic `global` and `nonlocal` emission (#1).

use std::collections::BTreeSet;

use crate::codegen::_global_expr::{scan_expr, scan_pattern, scan_target};
use crate::syntax::ast::{ModuleNode, ParamNode, Stmt, StmtKind};

/// Result of analyzing a function's variable bindings and outer assignments.
pub(super) struct FuncScopeInfo
{
    pub auto_globals: Vec<String>,
    pub auto_nonlocals: Vec<String>,
    pub child_enclosing: BTreeSet<String>,
}

/// Collect all top-level names bound in `module.body` (excluding nested `def`/`class` bodies).
pub(super) fn collect_module_globals(module: &ModuleNode) -> BTreeSet<String>
{
    let mut scan = ScopeScan::default();
    scan.scan_stmts(&module.body);
    let mut globals = scan.hard_locals;
    globals.extend(scan.soft_bindings);
    globals
}

/// Analyze `params` + `body` to determine needed `global`/`nonlocal` statements and child locals.
pub(super) fn analyze_func_scope(
    params: &[ParamNode],
    body: &[Stmt],
    module_globals: &BTreeSet<String>,
    enclosing_locals: &BTreeSet<String>,
) -> FuncScopeInfo
{
    let mut scan = ScopeScan::default();
    for p in params { scan.hard_locals.insert(p.name.clone()); }
    scan.scan_stmts(body);

    let mut auto_globals = Vec::new();
    let mut auto_nonlocals = Vec::new();
    let mut global_set = scan.explicit_globals.clone();
    for name in &scan.assigned
    {
        if scan.hard_locals.contains(name) { continue; }
        if enclosing_locals.contains(name) && !scan.explicit_globals.contains(name)
        {
            if !scan.explicit_nonlocals.contains(name) { auto_nonlocals.push(name.clone()); }
        }
        else if module_globals.contains(name) && !scan.explicit_nonlocals.contains(name)
        {
            global_set.insert(name.clone());
            if !scan.explicit_globals.contains(name) { auto_globals.push(name.clone()); }
        }
    }

    let mut child_enclosing = enclosing_locals.clone();
    for name in scan.hard_locals.into_iter().chain(scan.soft_bindings).chain(scan.explicit_nonlocals)
    {
        if !global_set.contains(&name) { child_enclosing.insert(name); }
    }
    FuncScopeInfo { auto_globals, auto_nonlocals, child_enclosing }
}

#[derive(Default)]
pub(super) struct ScopeScan
{
    pub hard_locals: BTreeSet<String>,
    pub soft_bindings: BTreeSet<String>,
    pub assigned: BTreeSet<String>,
    pub explicit_globals: BTreeSet<String>,
    pub explicit_nonlocals: BTreeSet<String>,
}

impl ScopeScan
{
    fn scan_stmts(&mut self, stmts: &[Stmt]) { for stmt in stmts { self.scan_stmt(stmt); } }

    fn scan_stmt(&mut self, stmt: &Stmt)
    {
        match &stmt.kind
        {
            StmtKind::Import { names } =>
            {
                for (n, al) in names
                {
                    let b = al.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n));
                    self.hard_locals.insert(b.to_string());
                }
            }
            StmtKind::ImportFrom { names, .. } =>
            {
                for (n, al) in names
                {
                    if n != "*" { self.hard_locals.insert(al.as_deref().unwrap_or(n).to_string()); }
                }
            }
            StmtKind::TypeAlias { name, .. } | StmtKind::InterfaceDef { name, .. } =>
            {
                self.hard_locals.insert(name.clone());
            }
            StmtKind::FuncDef { name, params, decorators, .. } =>
            {
                self.hard_locals.insert(name.clone());
                for d in decorators { scan_expr(self, d); }
                for p in params { if let Some(def) = &p.default { scan_expr(self, def); } }
            }
            StmtKind::ClassDef { name, bases, decorators, .. } =>
            {
                self.hard_locals.insert(name.clone());
                for d in decorators { scan_expr(self, d); }
                for b in bases { scan_expr(self, b); }
            }
            StmtKind::VarDecl { name, value, .. } =>
            {
                self.hard_locals.insert(name.clone());
                if let Some(v) = value { scan_expr(self, v); }
            }
            StmtKind::VarUnpack { target, value, .. } => { scan_target(self, target, true); scan_expr(self, value); }
            StmtKind::AnnAssign { target, value, .. } => { scan_target(self, target, false); if let Some(v) = value { scan_expr(self, v); } }
            StmtKind::Assign { target, value, .. } => { scan_target(self, target, false); scan_expr(self, value); }
            StmtKind::AssignChain { targets, value } =>
            {
                for t in targets { scan_target(self, t, false); }
                scan_expr(self, value);
            }
            StmtKind::Del { targets } => for t in targets { scan_target(self, t, false); },
            StmtKind::Global(ns) => self.explicit_globals.extend(ns.iter().cloned()),
            StmtKind::Nonlocal(ns) => self.explicit_nonlocals.extend(ns.iter().cloned()),
            StmtKind::With { items, body, .. } =>
            {
                for it in items
                {
                    scan_expr(self, &it.context);
                    if let Some(t) = &it.target { scan_target(self, t, true); }
                }
                self.scan_stmts(body);
            }
            StmtKind::For { target, iter_expr, body, orelse, .. } =>
            {
                scan_target(self, target, true);
                scan_expr(self, iter_expr);
                self.scan_stmts(body);
                self.scan_stmts(orelse);
            }
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } =>
            {
                scan_expr(self, test);
                self.scan_stmts(body);
                self.scan_stmts(orelse);
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                self.scan_stmts(body);
                for h in handlers
                {
                    if let Some(exc) = &h.exc_type { scan_expr(self, exc); }
                    if let Some(nm) = &h.name
                    {
                        self.hard_locals.insert(nm.clone());
                        self.assigned.insert(nm.clone());
                    }
                    self.scan_stmts(&h.body);
                }
                self.scan_stmts(orelse);
                self.scan_stmts(finalbody);
            }
            StmtKind::Match { subject, cases } =>
            {
                scan_expr(self, subject);
                for c in cases
                {
                    scan_pattern(self, &c.pattern);
                    if let Some(g) = &c.guard { scan_expr(self, g); }
                    self.scan_stmts(&c.body);
                }
            }
            StmtKind::Return { value } => if let Some(v) = value { scan_expr(self, v); },
            StmtKind::Raise { exc, cause } =>
            {
                if let Some(e) = exc { scan_expr(self, e); }
                if let Some(c) = cause { scan_expr(self, c); }
            }
            StmtKind::Assert { test, msg } =>
            {
                scan_expr(self, test);
                if let Some(m) = msg { scan_expr(self, m); }
            }
            StmtKind::ExprStmt(e) => scan_expr(self, e),
            StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
        }
    }
}
