//! Default-closed catalog of built-in/method call effects and implicit dunder hooks.
//! Any unrecognized built-in or method defaults to `CallEffect::Opaque`.

use crate::analysis::expr::dunders::binop_dunders;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::syntax::ast::{CmpOp, Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice, UnaryOp};
use crate::types::typesys::{Primitive, TType};

/// Static side-effect classification for a built-in function or container method call.
#[derive(Debug, Clone, Copy)]
pub(crate) enum CallEffect
{
    Pure,
    DictMutator,
    IterConsume { elem_dunders: &'static [&'static str] },
    ArgDunders(&'static [&'static str]),
    RecvAndArgDunders { recv: &'static [&'static str], arg: &'static [&'static str], first_arg_only: bool },
    RecvElemOnly(&'static [&'static str]),
    Opaque,
}

/// Complete list of Python dunder hooks whose definitions may carry implicit side effects.
pub(crate) const ALL_DUNDERS: &[&str] = &[
    "__add__", "__radd__", "__sub__", "__rsub__", "__mul__", "__rmul__", "__truediv__", "__rtruediv__",
    "__floordiv__", "__rfloordiv__", "__mod__", "__rmod__", "__pow__", "__rpow__", "__matmul__", "__rmatmul__",
    "__iadd__", "__isub__", "__imul__", "__itruediv__", "__ifloordiv__", "__imod__", "__ipow__",
    "__iand__", "__ior__", "__ixor__", "__ilshift__", "__irshift__", "__imatmul__",
    "__and__", "__rand__", "__or__", "__ror__", "__xor__", "__rxor__", "__lshift__", "__rlshift__",
    "__rshift__", "__rrshift__", "__neg__", "__pos__", "__invert__", "__bool__", "__len__",
    "__lt__", "__le__", "__gt__", "__ge__", "__eq__", "__ne__", "__contains__", "__getitem__",
    "__setitem__", "__delitem__", "__format__", "__str__", "__repr__", "__abs__", "__hash__",
    "__int__", "__float__", "__bytes__", "__round__", "__index__", "__divmod__", "__rdivmod__",
    "__iter__", "__next__", "__reversed__", "__enter__", "__exit__", "__aiter__", "__anext__",
    "__aenter__", "__aexit__",
];

/// Classify a built-in function call; defaults to `CallEffect::Opaque` if unknown.
pub(crate) fn builtin_effect(name: &str) -> CallEffect
{
    if EXCEPTION_NAMES.contains(&name) { return CallEffect::Pure; }
    match name
    {
        "any" | "all" => CallEffect::IterConsume { elem_dunders: &["__bool__", "__len__"] },
        "list" | "tuple" => CallEffect::IterConsume { elem_dunders: &[] },
        "set" | "dict" => CallEffect::IterConsume { elem_dunders: &["__hash__", "__eq__"] },
        "sorted" | "min" | "max" => CallEffect::IterConsume { elem_dunders: &["__lt__", "__le__"] },
        "sum" => CallEffect::IterConsume { elem_dunders: &["__add__", "__radd__"] },
        "print" | "str" | "repr" => CallEffect::ArgDunders(&["__str__", "__repr__"]),
        "len" => CallEffect::ArgDunders(&["__len__"]),
        "bool" => CallEffect::ArgDunders(&["__bool__", "__len__"]),
        "hash" => CallEffect::ArgDunders(&["__hash__"]),
        "abs" => CallEffect::ArgDunders(&["__abs__"]),
        "int" => CallEffect::ArgDunders(&["__int__", "__index__"]),
        "float" => CallEffect::ArgDunders(&["__float__"]),
        "bytes" => CallEffect::ArgDunders(&["__bytes__"]),
        "round" => CallEffect::ArgDunders(&["__round__"]),
        "pow" => CallEffect::ArgDunders(&["__pow__", "__rpow__"]),
        "divmod" => CallEffect::ArgDunders(&["__divmod__", "__rdivmod__"]),
        "reversed" | "iter" => CallEffect::ArgDunders(&["__reversed__", "__iter__"]),
        "ord" | "chr" | "id" | "isinstance" | "issubclass" | "callable" | "enumerate"
        | "zip" | "range" | "input" | "type" => CallEffect::Pure,
        _ => CallEffect::Opaque,
    }
}

/// Classify a container/builtin method call; unknown methods ALWAYS default to `CallEffect::Opaque`.
pub(crate) fn container_method_effect(recv_ty: &TType, attr: &str, has_keywords: bool) -> CallEffect
{
    match recv_ty
    {
        TType::Primitive(Primitive::Str) => match attr
        {
            "format" => CallEffect::ArgDunders(&["__format__", "__str__", "__repr__"]),
            "join" => CallEffect::IterConsume { elem_dunders: &[] },
            "strip" | "lstrip" | "rstrip" | "lower" | "upper" | "title" | "split" | "rsplit"
            | "splitlines" | "replace" | "startswith" | "endswith" | "find" | "rfind"
            | "index" | "count" | "encode" | "ljust" | "rjust" | "center" | "zfill"
            | "isdigit" | "isalpha" | "isalnum" | "isspace" => CallEffect::Pure,
            _ => CallEffect::Opaque,
        },
        TType::Primitive(Primitive::Bytes) => match attr
        {
            "decode" | "strip" | "split" | "startswith" | "endswith" => CallEffect::Pure,
            _ => CallEffect::Opaque,
        },
        TType::Primitive(Primitive::Int | Primitive::Bool) =>
            if attr == "bit_length" { CallEffect::Pure } else { CallEffect::Opaque },
        TType::Primitive(Primitive::Float) =>
            if attr == "is_integer" { CallEffect::Pure } else { CallEffect::Opaque },
        TType::Range => if matches!(attr, "count" | "index") { CallEffect::Pure } else { CallEffect::Opaque },
        TType::Tuple { .. } => match attr
        {
            "index" | "count" => CallEffect::RecvAndArgDunders { recv: &["__eq__"], arg: &["__eq__"], first_arg_only: false },
            _ => CallEffect::Opaque,
        },
        TType::Set(_) => match attr
        {
            "add" | "remove" | "discard" => CallEffect::RecvAndArgDunders { recv: &["__hash__", "__eq__"], arg: &["__hash__", "__eq__"], first_arg_only: false },
            "union" | "intersection" | "difference" | "symmetric_difference"
            | "issubset" | "issuperset" | "isdisjoint" => CallEffect::RecvAndArgDunders { recv: &["__hash__", "__eq__"], arg: &["__hash__", "__eq__"], first_arg_only: false },
            "clear" | "pop" | "copy" => CallEffect::Pure,
            _ => CallEffect::Opaque,
        },
        TType::List(_) => match attr
        {
            "append" | "insert" | "pop" | "clear" | "reverse" | "copy" => CallEffect::Pure,
            "extend" => CallEffect::IterConsume { elem_dunders: &[] },
            "sort" => if has_keywords { CallEffect::Opaque } else { CallEffect::RecvElemOnly(&["__lt__", "__le__"]) },
            "index" | "count" | "remove" => CallEffect::RecvAndArgDunders { recv: &["__eq__"], arg: &["__eq__"], first_arg_only: false },
            _ => CallEffect::Opaque,
        },
        TType::Dict(_, _) | TType::TypedDict(_) => match attr
        {
            "get" => CallEffect::RecvAndArgDunders { recv: &["__hash__", "__eq__"], arg: &["__hash__", "__eq__"], first_arg_only: true },
            "update" => CallEffect::RecvAndArgDunders { recv: &["__hash__", "__eq__"], arg: &["__hash__", "__eq__"], first_arg_only: false },
            "keys" | "values" | "items" | "copy" => CallEffect::Pure,
            "pop" | "clear" | "popitem" => CallEffect::DictMutator,
            _ => CallEffect::Opaque,
        },
        TType::Module(m) => if matches!(m.name.as_str(), "math" | "re" | "json" | "datetime") { CallEffect::Pure } else { CallEffect::Opaque },
        _ => CallEffect::Opaque,
    }
}

/// Visit implicit dunder hooks triggered directly by `expr`.
/// Callback receives `(operand_expr, dunders, nested_container_traversal)`.
pub(crate) fn visit_expr_implicit_dunders(
    expr: &Expr,
    is_local: &impl Fn(&str) -> bool,
    hit: &mut impl FnMut(&Expr, &[&str], bool) -> bool,
) -> bool
{
    match &expr.kind
    {
        ExprKind::Binary { op, left, right } => binop_dunders(*op).is_some_and(|(f, r)| hit(left, &[f], false) || hit(right, &[r], false)),
        ExprKind::Unary { op, operand } => hit(operand, match op { UnaryOp::Neg => &["__neg__"], UnaryOp::Pos => &["__pos__"], UnaryOp::BitNot => &["__invert__"], UnaryOp::Not => &["__bool__", "__len__"] }, false),
        ExprKind::Compare { left, ops, comparators } =>
        {
            let mut prev = left.as_ref();
            for (op, comp) in ops.iter().zip(comparators.iter())
            {
                let stop = match op
                {
                    CmpOp::Lt => hit(prev, &["__lt__"], false) || hit(comp, &["__gt__"], false),
                    CmpOp::LtE => hit(prev, &["__le__"], false) || hit(comp, &["__ge__"], false),
                    CmpOp::Gt => hit(prev, &["__gt__"], false) || hit(comp, &["__lt__"], false),
                    CmpOp::GtE => hit(prev, &["__ge__"], false) || hit(comp, &["__le__"], false),
                    CmpOp::Eq => hit(prev, &["__eq__"], true) || hit(comp, &["__eq__"], true),
                    CmpOp::NotEq => hit(prev, &["__ne__", "__eq__"], true) || hit(comp, &["__ne__", "__eq__"], true),
                    CmpOp::In | CmpOp::NotIn => hit(prev, &["__hash__", "__eq__"], true) || hit(comp, &["__contains__", "__iter__", "__eq__"], true),
                    _ => false,
                };
                if stop { return true; }
                prev = comp;
            }
            false
        }
        ExprKind::Set(es) => es.iter().any(|e| hit(e, &["__hash__", "__eq__"], true)),
        ExprKind::Dict(es) => es.iter().any(|(k, _)| k.as_ref().is_some_and(|ke| hit(ke, &["__hash__", "__eq__"], true))),
        ExprKind::Subscript { value, slice } =>
            hit(value, &["__getitem__"], false)
                || matches!(slice.as_ref(), SubscriptSlice::Index(i) if hit(i, &["__hash__", "__eq__"], true)),
        ExprKind::FString { parts } => parts.iter().any(|p| matches!(p, FStringPart::Interp { expr: sub, .. } if hit(sub, &["__format__", "__str__", "__repr__"], true))),
        ExprKind::BoolOp { values, .. } => values.iter().take(values.len().saturating_sub(1)).any(|v| hit(v, &["__bool__", "__len__"], false)),
        ExprKind::IfExp { test, .. } => hit(test, &["__bool__", "__len__"], false),
        ExprKind::Starred(inner) => hit(inner, &["__iter__", "__next__"], false),
        ExprKind::Call { func, args, .. } => matches!(&func.kind, ExprKind::Name(n) if !is_local(n) && match builtin_effect(n)
        {
            CallEffect::ArgDunders(ds) => args.iter().any(|a| hit(a, ds, true)),
            CallEffect::IterConsume { elem_dunders } => args.iter().any(|a| hit(a, if elem_dunders.is_empty() { &["__iter__", "__next__"] } else { elem_dunders }, true)),
            _ => false,
        }),
        _ => false,
    }
}

/// Visit implicit dunder hooks triggered directly by a statement's header (`if`/`while`/`for`/`with`/`del`/`assert`).
pub(crate) fn visit_stmt_implicit_dunders(stmt: &Stmt, hit: &mut impl FnMut(&Expr, &[&str], bool) -> bool) -> bool
{
    match &stmt.kind
    {
        StmtKind::If { test, .. } | StmtKind::While { test, .. } | StmtKind::Assert { test, .. } =>
            hit(test, &["__bool__", "__len__"], false),
        StmtKind::For { iter_expr, is_async, .. } =>
            hit(iter_expr, if *is_async { &["__aiter__", "__anext__"] } else { &["__iter__", "__next__"] }, false),
        StmtKind::With { items, is_async, .. } =>
            items.iter().any(|it| hit(&it.context, if *is_async { &["__aenter__", "__aexit__"] } else { &["__enter__", "__exit__"] }, false)),
        StmtKind::Del { targets } => targets.iter().any(|t| matches!(&t.kind, ExprKind::Subscript { value, slice } if
            hit(value, &["__delitem__"], false) || matches!(slice.as_ref(), SubscriptSlice::Index(i) if hit(i, &["__hash__", "__eq__"], true)))),
        StmtKind::Assign { target, op: Some(op_s), .. } =>
            crate::analysis::stmt::assign_sub::aug_binop(op_s).and_then(binop_dunders).is_some_and(|(f, _)| { let ip = format!("__i{}", &f[2..]); hit(target, &[ip.as_str(), f], false) }),
        _ => false,
    }
}
