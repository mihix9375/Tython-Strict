//! Operator precedence tables and postfix/comprehension expression emitters.

use crate::codegen::expr_emit::{emit_expr, emit_prec};
use crate::syntax::ast::{BinOp, BoolOpKind, CmpOp, Comprehension, Expr, ExprKind, SubscriptSlice, UnaryOp};

pub(super) fn prec(expr: &Expr) -> u8
{
    match &expr.kind
    {
        ExprKind::Lambda { .. } => 1,
        ExprKind::IfExp { .. } => 2,
        ExprKind::BoolOp { op: BoolOpKind::Or, .. } => 3,
        ExprKind::BoolOp { op: BoolOpKind::And, .. } => 4,
        ExprKind::Unary { op: UnaryOp::Not, .. } => 5,
        ExprKind::Compare { .. } => 6,
        ExprKind::Binary { op, .. } => binop_prec(*op),
        ExprKind::Unary { .. } => 13,
        ExprKind::Await(_) => 15,
        ExprKind::Attribute { .. } | ExprKind::Subscript { .. } | ExprKind::Call { .. } => 16,
        ExprKind::NamedExpr { .. } => 17,
        _ => 17,
    }
}

pub(super) fn binop_prec(op: BinOp) -> u8
{
    match op
    {
        BinOp::BitOr => 7,
        BinOp::BitXor => 8,
        BinOp::BitAnd => 9,
        BinOp::LShift | BinOp::RShift => 10,
        BinOp::Add | BinOp::Sub => 11,
        BinOp::Mult | BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::MatMult => 12,
        BinOp::Pow => 14,
    }
}

pub(super) fn binop_str(op: BinOp) -> &'static str
{
    match op
    {
        BinOp::Add => "+", BinOp::Sub => "-", BinOp::Mult => "*", BinOp::Div => "/",
        BinOp::FloorDiv => "//", BinOp::Mod => "%", BinOp::Pow => "**",
        BinOp::BitAnd => "&", BinOp::BitOr => "|", BinOp::BitXor => "^",
        BinOp::LShift => "<<", BinOp::RShift => ">>", BinOp::MatMult => "@",
    }
}

pub(super) fn cmpop_str(op: CmpOp) -> &'static str
{
    match op
    {
        CmpOp::Eq => "==", CmpOp::NotEq => "!=", CmpOp::Lt => "<", CmpOp::LtE => "<=",
        CmpOp::Gt => ">", CmpOp::GtE => ">=", CmpOp::Is => "is", CmpOp::IsNot => "is not",
        CmpOp::In => "in", CmpOp::NotIn => "not in",
    }
}

pub(super) fn emit_float(f: f64) -> String
{
    if f.is_finite() { format!("{f:?}") }
    else if f.is_nan() { "float('nan')".into() }
    else if f.is_sign_positive() { "float('inf')".into() }
    else { "float('-inf')".into() }
}

pub(super) fn emit_subscript(value: &Expr, slice: &SubscriptSlice) -> String
{
    let base = emit_prec(value, 16);
    match slice
    {
        SubscriptSlice::Index(idx) => match &idx.kind
        {
            ExprKind::Tuple(xs) if xs.iter().any(|x| matches!(&x.kind, ExprKind::Slice { .. })) =>
                format!("{base}[{}]", xs.iter().map(emit_expr).collect::<Vec<_>>().join(", ")),
            _ => format!("{base}[{}]", emit_expr(idx)),
        },
        SubscriptSlice::Slice { lower, upper, step } =>
        {
            let lo = lower.as_deref().map(emit_expr).unwrap_or_default();
            let hi = upper.as_deref().map(emit_expr).unwrap_or_default();
            if let Some(st) = step { format!("{base}[{lo}:{hi}:{}]", emit_expr(st)) }
            else { format!("{base}[{lo}:{hi}]") }
        }
    }
}

pub(super) fn emit_call(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)]) -> String
{
    if matches!(&func.kind, ExprKind::Name(n) if n == "isinstance")
        && args.len() == 2
        && keywords.is_empty()
        && !matches!(args[0].kind, ExprKind::Starred(_))
        && !matches!(args[1].kind, ExprKind::Starred(_))
        && checks_int_without_bool(&args[1])
    {
        let ty_spec = emit_expr(&args[1]);
        if let ExprKind::Name(nm) = &args[0].kind
        {
            return format!("(isinstance({nm}, {ty_spec}) and not isinstance({nm}, bool))");
        }
        let obj = emit_expr(&args[0]);
        return format!(
            "(isinstance((_tython_v := {obj}), {ty_spec}) and not isinstance(_tython_v, bool))"
        );
    }
    let mut parts: Vec<String> = args.iter().map(emit_expr).collect();
    for (kw, val) in keywords
    {
        match kw
        {
            Some(name) => parts.push(format!("{name}={}", emit_expr(val))),
            None => parts.push(format!("**{}", emit_prec(val, 3))),
        }
    }
    format!("{}({})", emit_prec(func, 16), parts.join(", "))
}

fn checks_int_without_bool(expr: &Expr) -> bool
{
    let (mut has_int, mut has_bool) = (false, false);
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Name(id) if id == "int" => has_int = true,
            ExprKind::Name(id) if id == "bool" => has_bool = true,
            ExprKind::Tuple(elts) => stack.extend(elts.iter()),
            ExprKind::Binary { op: BinOp::BitOr, left, right } =>
            {
                stack.push(left);
                stack.push(right);
            }
            _ => {}
        }
    }
    has_int && !has_bool
}

pub(super) fn emit_gens(gens: &[Comprehension]) -> String
{
    gens.iter().map(|g|
    {
        let pfx = if g.is_async { "async " } else { "" };
        let ifs: String = g.ifs.iter().map(|c| format!(" if {}", emit_prec(c, 3))).collect();
        format!("{pfx}for {} in {}{ifs}", emit_expr(&g.target), emit_prec(&g.iter, 3))
    }).collect::<Vec<_>>().join(" ")
}
