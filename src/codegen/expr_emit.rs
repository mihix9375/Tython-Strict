//! Python 3.12+ expression and pattern code emission (with iterative binary/unary chains).

use crate::codegen::_expr_ops::{
    binop_prec, binop_str, cmpop_str, emit_call, emit_float, emit_gens, emit_subscript, prec,
};
use crate::codegen::_py_repr::{emit_fstring, py_repr_bytes, py_repr_str};
use crate::syntax::ast::{BinOp, BoolOpKind, Expr, ExprKind, ParamKind, ParamNode, UnaryOp};

pub use crate::codegen::_pat_emit::emit_pattern;
pub use crate::codegen::_py_repr::{prim_name, py_repr_literal};

enum OpFrame<'a>
{
    Eval(&'a Expr, u8),
    FinishBin { op_str: &'static str, need_parens: bool },
    FinishUnary { prefix: &'static str, need_parens: bool },
}

/// Render an `Expr` AST node into a valid Python 3.12+ expression string.
pub fn emit_expr(expr: &Expr) -> String
{
    emit_prec(expr, 0)
}

pub(super) fn emit_prec(expr: &Expr, min_prec: u8) -> String
{
    if !matches!(&expr.kind, ExprKind::Binary { .. } | ExprKind::Unary { .. })
    {
        let p = prec(expr);
        let inner = emit_raw(expr);
        return if p < min_prec { format!("({inner})") } else { inner };
    }
    let mut work = vec![OpFrame::Eval(expr, min_prec)];
    let mut out: Vec<String> = Vec::new();
    while let Some(frame) = work.pop()
    {
        match frame
        {
            OpFrame::Eval(cur, req_prec) => match &cur.kind
            {
                ExprKind::Binary { op, left, right } =>
                {
                    let p = binop_prec(*op);
                    let need_parens = p < req_prec;
                    let (lp, rp) = if *op == BinOp::Pow { (p + 1, p) } else { (p, p + 1) };
                    work.push(OpFrame::FinishBin { op_str: binop_str(*op), need_parens });
                    work.push(OpFrame::Eval(right, rp));
                    work.push(OpFrame::Eval(left, lp));
                }
                ExprKind::Unary { op, operand } =>
                {
                    let p = if *op == UnaryOp::Not { 5 } else { 13 };
                    let need_parens = p < req_prec;
                    let prefix = match op
                    {
                        UnaryOp::Not => "not ",
                        UnaryOp::Neg => "-",
                        UnaryOp::Pos => "+",
                        UnaryOp::BitNot => "~",
                    };
                    work.push(OpFrame::FinishUnary { prefix, need_parens });
                    work.push(OpFrame::Eval(operand, p));
                }
                _ =>
                {
                    let p = prec(cur);
                    let inner = emit_raw(cur);
                    out.push(if p < req_prec { format!("({inner})") } else { inner });
                }
            },
            OpFrame::FinishBin { op_str, need_parens } =>
            {
                let right = out.pop().unwrap_or_default();
                let left = out.pop().unwrap_or_default();
                let s = if need_parens { format!("({left} {op_str} {right})") }
                else { format!("{left} {op_str} {right}") };
                out.push(s);
            }
            OpFrame::FinishUnary { prefix, need_parens } =>
            {
                let inner = out.pop().unwrap_or_default();
                let s = if need_parens { format!("({prefix}{inner})") }
                else { format!("{prefix}{inner}") };
                out.push(s);
            }
        }
    }
    out.pop().unwrap_or_default()
}

fn emit_raw(expr: &Expr) -> String
{
    match &expr.kind
    {
        ExprKind::Bool(b) => if *b { "True".into() } else { "False".into() },
        ExprKind::Int(n) => n.clone(),
        ExprKind::Float(f) => emit_float(*f),
        ExprKind::Complex(f) => format!("{}j", emit_float(*f)),
        ExprKind::Str(s) => py_repr_str(s),
        ExprKind::RawPyStr(raw) => raw.clone(),
        ExprKind::Bytes(b) => py_repr_bytes(b),
        ExprKind::NoneLit => "None".into(),
        ExprKind::Ellipsis => "...".into(),
        ExprKind::FString { parts } => emit_fstring(parts),
        ExprKind::Name(n) => n.clone(),
        ExprKind::Unary { .. } | ExprKind::Binary { .. } => emit_prec(expr, 0),
        ExprKind::BoolOp { op, values } =>
        {
            let p = if *op == BoolOpKind::Or { 3 } else { 4 };
            let sep = if *op == BoolOpKind::Or { " or " } else { " and " };
            values.iter().map(|v| emit_prec(v, p + 1)).collect::<Vec<_>>().join(sep)
        }
        ExprKind::Compare { left, ops, comparators } =>
        {
            let mut out = emit_prec(left, 7);
            for (op, rhs) in ops.iter().zip(comparators.iter())
            {
                out.push_str(&format!(" {} {}", cmpop_str(*op), emit_prec(rhs, 7)));
            }
            out
        }
        ExprKind::IfExp { test, body, orelse } =>
        {
            format!("{} if {} else {}", emit_prec(body, 3), emit_prec(test, 3), emit_prec(orelse, 2))
        }
        ExprKind::Attribute { value, attr } =>
        {
            let recv = if matches!(value.kind, ExprKind::Int(_))
            {
                format!("({})", emit_raw(value))
            }
            else { emit_prec(value, 16) };
            format!("{recv}.{attr}")
        }
        ExprKind::Subscript { value, slice } => emit_subscript(value, slice),
        ExprKind::Slice { lower, upper, step } =>
        {
            let lo = lower.as_deref().map(emit_expr).unwrap_or_default();
            let hi = upper.as_deref().map(emit_expr).unwrap_or_default();
            if let Some(st) = step { format!("{lo}:{hi}:{}", emit_expr(st)) } else { format!("{lo}:{hi}") }
        }
        ExprKind::Call { func, args, keywords } => emit_call(func, args, keywords),
        ExprKind::List(xs) => format!("[{}]", join_exprs(xs)),
        ExprKind::Set(xs) => if xs.is_empty() { "set()".into() } else { format!("{{{}}}", join_exprs(xs)) },
        ExprKind::Tuple(xs) => match xs.len()
        {
            0 => "()".into(),
            1 => format!("({},)", emit_expr(&xs[0])),
            _ => format!("({})", join_exprs(xs)),
        },
        ExprKind::Dict(entries) =>
        {
            let parts: Vec<String> = entries.iter().map(|(k, v)| match k
            {
                Some(key) => format!("{}: {}", emit_expr(key), emit_expr(v)),
                None => format!("**{}", emit_prec(v, 7)),
            }).collect();
            format!("{{{}}}", parts.join(", "))
        }
        ExprKind::ListComp { elt, generators } => format!("[{} {}]", emit_expr(elt), emit_gens(generators)),
        ExprKind::SetComp { elt, generators } => format!("{{{} {}}}", emit_expr(elt), emit_gens(generators)),
        ExprKind::GeneratorExp { elt, generators } => format!("({} {})", emit_expr(elt), emit_gens(generators)),
        ExprKind::DictComp { key, value, generators } =>
        {
            format!("{{{}: {} {}}}", emit_expr(key), emit_expr(value), emit_gens(generators))
        }
        ExprKind::Lambda { params, body } =>
        {
            if params.is_empty() { format!("lambda: {}", emit_expr(body)) }
            else { format!("lambda {}: {}", emit_lambda_params(params), emit_expr(body)) }
        }
        ExprKind::Await(inner) => format!("await {}", emit_prec(inner, 16)),
        ExprKind::Yield(Some(v)) => format!("(yield {})", emit_expr(v)),
        ExprKind::Yield(None) => "(yield)".into(),
        ExprKind::YieldFrom(v) => format!("(yield from {})", emit_expr(v)),
        ExprKind::Starred(inner) => format!("*{}", emit_prec(inner, 7)),
        ExprKind::NamedExpr { target, value } => format!("({target} := {})", emit_expr(value)),
    }
}

fn join_exprs(xs: &[Expr]) -> String { xs.iter().map(emit_expr).collect::<Vec<_>>().join(", ") }

fn emit_lambda_params(params: &[ParamNode]) -> String
{
    let (mut parts, mut saw_posonly, mut saw_sep) = (Vec::new(), false, false);
    for p in params
    {
        if p.kind == ParamKind::PosOnly { saw_posonly = true; }
        else if saw_posonly { parts.push("/".to_string()); saw_posonly = false; }
        if p.kind == ParamKind::KwOnly && !saw_sep { parts.push("*".to_string()); saw_sep = true; }
        else if p.kind == ParamKind::VarArgs { saw_sep = true; }
        let mut s = match p.kind { ParamKind::VarArgs => format!("*{}", p.name), ParamKind::KwArgs => format!("**{}", p.name), _ => p.name.clone() };
        if let Some(def) = &p.default { s.push_str(&format!("={}", emit_expr(def))); }
        parts.push(s);
    }
    if saw_posonly { parts.push("/".to_string()); }
    parts.join(", ")
}