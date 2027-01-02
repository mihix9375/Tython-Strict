//! Static condition evaluator for `.pyi` version/platform guards and `if TYPE_CHECKING:` (`#288`).

use crate::analysis::modules::pyi::types::{expr_chain, strip_typing_prefix};
use crate::syntax::ast::{BoolOpKind, CmpOp, Expr, ExprKind, Stmt, StmtKind, UnaryOp};

const PY_VERSION: (i64, i64, i64) = (3, 12, 0);

fn current_platform() -> &'static str
{
    if cfg!(windows) { "win32" }
    else if cfg!(target_os = "macos") { "darwin" }
    else { "linux" }
}

/// Return `true` if `test` is `TYPE_CHECKING` or `typing.TYPE_CHECKING`.
pub(crate) fn is_type_checking_guard(test: &Expr) -> bool
{
    expr_chain(test).is_some_and(|c| strip_typing_prefix(&c) == "TYPE_CHECKING")
}

/// Evaluate a `.pyi` top-level or class-body `if` guard statically.
pub(crate) fn eval_pyi_if(test: &Expr) -> Option<bool>
{
    match &test.kind
    {
        ExprKind::Bool(b) => Some(*b),
        ExprKind::Name(_) | ExprKind::Attribute { .. } if is_type_checking_guard(test) => Some(true),
        ExprKind::Unary { op: UnaryOp::Not, operand } => eval_pyi_if(operand).map(|v| !v),
        ExprKind::BoolOp { op, values } =>
        {
            let mut acc = *op == BoolOpKind::And;
            for v in values
            {
                let ev = eval_pyi_if(v)?;
                acc = if *op == BoolOpKind::And { acc && ev } else { acc || ev };
            }
            Some(acc)
        }
        ExprKind::Compare { left, ops, comparators } if ops.len() == 1 && comparators.len() == 1 =>
            eval_cmp(left, ops[0], &comparators[0]),
        _ => None,
    }
}

fn eval_cmp(left: &Expr, op: CmpOp, right: &Expr) -> Option<bool>
{
    let l_chain = expr_chain(left);
    let r_chain = expr_chain(right);
    if l_chain.as_deref() == Some("sys.version_info")
    {
        let rhs = parse_version_tuple(right)?;
        return cmp_ord(PY_VERSION, rhs, op);
    }
    if r_chain.as_deref() == Some("sys.version_info")
    {
        let lhs = parse_version_tuple(left)?;
        return cmp_ord(lhs, PY_VERSION, op);
    }
    if l_chain.as_deref() == Some("sys.platform")
    {
        if let ExprKind::Str(s) = &right.kind { return cmp_str(current_platform(), s, op); }
    }
    if r_chain.as_deref() == Some("sys.platform")
    {
        if let ExprKind::Str(s) = &left.kind { return cmp_str(s, current_platform(), op); }
    }
    None
}

fn parse_version_tuple(expr: &Expr) -> Option<(i64, i64, i64)>
{
    let ExprKind::Tuple(es) = &expr.kind else { return None; };
    let num = |e: &Expr| match &e.kind { ExprKind::Int(s) => s.parse::<i64>().ok(), _ => None };
    match es.as_slice()
    {
        [a] => Some((num(a)?, 0, 0)),
        [a, b] => Some((num(a)?, num(b)?, 0)),
        [a, b, c] => Some((num(a)?, num(b)?, num(c)?)),
        _ => None,
    }
}

fn cmp_ord<T: Ord>(a: T, b: T, op: CmpOp) -> Option<bool>
{
    Some(match op
    {
        CmpOp::Eq => a == b,
        CmpOp::NotEq => a != b,
        CmpOp::Lt => a < b,
        CmpOp::LtE => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::GtE => a >= b,
        _ => return None,
    })
}

fn cmp_str(a: &str, b: &str, op: CmpOp) -> Option<bool>
{
    match op { CmpOp::Eq => Some(a == b), CmpOp::NotEq => Some(a != b), _ => None }
}

/// Flatten `.pyi` statements by selecting active `if`/`elif`/`else` branches.
pub(crate) fn flatten_pyi_stmts<'a>(stmts: &'a [Stmt]) -> Vec<&'a Stmt>
{
    let mut out = Vec::new();
    for s in stmts
    {
        if let StmtKind::If { test, body, orelse } = &s.kind
        {
            match eval_pyi_if(test)
            {
                Some(true) => out.extend(flatten_pyi_stmts(body)),
                Some(false) => out.extend(flatten_pyi_stmts(orelse)),
                None => out.extend(flatten_pyi_stmts(body)),
            }
        }
        else { out.push(s); }
    }
    out
}
