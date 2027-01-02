//! Control-flow termination and break-reachability analysis.

use std::collections::{HashMap, HashSet};

use crate::syntax::ast::{ExprKind, NodeId, PatternKind, Stmt, StmtKind};
use crate::types::typesys::TType;

pub(crate) fn contains_break(stmts: &[Stmt]) -> bool
{
    let mut stack: Vec<&Stmt> = stmts.iter().collect();
    while let Some(s) = stack.pop()
    {
        match &s.kind
        {
            StmtKind::Break => return true,
            StmtKind::If { body, orelse, .. } => { stack.extend(body.iter()); stack.extend(orelse.iter()); }
            StmtKind::For { orelse, .. } | StmtKind::While { orelse, .. } => stack.extend(orelse.iter()),
            StmtKind::With { body, .. } => stack.extend(body.iter()),
            StmtKind::Match { cases, .. } => for c in cases { stack.extend(c.body.iter()); },
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                stack.extend(body.iter());
                stack.extend(orelse.iter());
                stack.extend(finalbody.iter());
                for h in handlers { stack.extend(h.body.iter()); }
            }
            _ => {}
        }
    }
    false
}

/// Return `true` if control flow cannot fall off the end of `stmts`.
pub fn block_terminates(stmts: &[Stmt], exhausted_matches: &HashSet<NodeId>) -> bool
{
    block_terminates_inner(stmts, exhausted_matches, None, None)
}

/// Return `true` if control flow terminates via returns, raises, `Never` calls, or infinite loops.
pub(crate) fn block_terminates_with_never(
    stmts: &[Stmt],
    exhausted_matches: &HashSet<NodeId>,
    expr_types: &HashMap<NodeId, TType>,
    suppress_with: &HashSet<NodeId>,
) -> bool
{
    block_terminates_inner(stmts, exhausted_matches, Some(expr_types), Some(suppress_with))
}

fn block_terminates_inner(stmts: &[Stmt], ex: &HashSet<NodeId>, et: Option<&HashMap<NodeId, TType>>, sw: Option<&HashSet<NodeId>>) -> bool
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::Return { .. } | StmtKind::Raise { .. } | StmtKind::Break | StmtKind::Continue => return true,
            StmtKind::ExprStmt(e) if matches!(e.kind, ExprKind::Call { .. } | ExprKind::Await(_)) && et.and_then(|m| m.get(&e.id)).is_some_and(|t| matches!(t, TType::Never)) => return true,
            StmtKind::While { test, body, orelse } =>
            {
                if et.is_some() && matches!(test.kind, ExprKind::Bool(true)) && !contains_break(body) && orelse.is_empty() { return true; }
                if !orelse.is_empty() && !contains_break(body) && block_terminates_inner(orelse, ex, et, sw) { return true; }
            }
            StmtKind::For { body, orelse, .. } if !orelse.is_empty() && !contains_break(body) && block_terminates_inner(orelse, ex, et, sw) => return true,
            StmtKind::With { body, .. } if !sw.is_some_and(|s| s.contains(&stmt.id)) && block_terminates_inner(body, ex, et, sw) => return true,
            StmtKind::If { body, orelse, .. } if !orelse.is_empty() && block_terminates_inner(body, ex, et, sw) && block_terminates_inner(orelse, ex, et, sw) => return true,
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                if !finalbody.is_empty() && block_terminates_inner(finalbody, ex, et, sw) { return true; }
                let norm = block_terminates_inner(body, ex, et, sw) || (!orelse.is_empty() && block_terminates_inner(orelse, ex, et, sw));
                if norm && handlers.iter().all(|h| block_terminates_inner(&h.body, ex, et, sw)) { return true; }
            }
            StmtKind::Match { cases, .. } =>
            {
                let catchall = cases.iter().any(|c| c.guard.is_none() && matches!(&c.pattern.kind, PatternKind::MatchAs { pattern: None, .. }));
                if !cases.is_empty() && (ex.contains(&stmt.id) || catchall) && cases.iter().all(|c| block_terminates_inner(&c.body, ex, et, sw)) { return true; }
            }
            _ => {}
        }
    }
    false
}
