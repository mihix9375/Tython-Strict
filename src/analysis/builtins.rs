//! Built-in functions, exception types, and runtime type expressions for Tython.

use std::collections::BTreeSet;

use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{BinOp, Expr, ExprKind};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, ClassType, FuncType, ParamType, Primitive, TType};

pub use crate::analysis::_attr_resolve::resolve_attribute;

/// Dynamic builtins forbidden in Tython Strict (`TY301`).
pub const FORBIDDEN_CALLS: &[&str] = &[
    "eval", "exec", "compile", "setattr", "delattr", "globals", "locals", "__import__", "getattr",
];

/// Recognized built-in decorators allowed without prior definition.
pub const BUILTIN_DECORATORS: &[&str] = &[
    "boundary", "dataclass", "staticmethod", "classmethod", "property",
];

/// Standard Python built-in exception class names.
pub const EXCEPTION_NAMES: &[&str] = &[
    "BaseException", "Exception", "ValueError", "TypeError", "KeyError",
    "IndexError", "RuntimeError", "LookupError", "AttributeError",
    "OSError", "FileNotFoundError", "ZeroDivisionError",
    "AssertionError", "NotImplementedError",
];

fn p(name: &str, ty: TType, has_default: bool) -> ParamType
{
    ParamType { name: name.to_string(), ty, has_default }
}

fn fn_t(params: Vec<ParamType>, ret: TType) -> TType
{
    TType::Func(FuncType { params, ret: Box::new(ret), type_params: Vec::new() })
}

/// Return the static type of a built-in value, function, or exception class.
pub fn lookup_builtin_value(name: &str) -> Option<TType>
{
    let ty = match name
    {
        "True" | "False" => TType::bool(),
        "None" => TType::none(),
        "abs" => fn_t(vec![p("x", TType::float(), false)], TType::float()),
        "round" => fn_t(vec![p("n", TType::float(), false), p("d", TType::int(), true)], TType::float()),
        "ord" => fn_t(vec![p("c", TType::str(), false)], TType::int()),
        "chr" => fn_t(vec![p("i", TType::int(), false)], TType::str()),
        "id" | "hash" => fn_t(vec![p("obj", TType::Unknown, false)], TType::int()),
        "repr" => fn_t(vec![p("obj", TType::Unknown, false)], TType::str()),
        "print" => fn_t(vec![p("*args", TType::Unknown, true)], TType::none()),
        "input" => fn_t(vec![p("prompt", TType::str(), true)], TType::str()),
        "int" => fn_t(vec![p("x", TType::Unknown, true)], TType::int()),
        "float" => fn_t(vec![p("x", TType::Unknown, true)], TType::float()),
        "str" => fn_t(vec![p("x", TType::Unknown, true)], TType::str()),
        "bool" => fn_t(vec![p("x", TType::Unknown, true)], TType::bool()),
        "bytes" => fn_t(vec![p("x", TType::Unknown, true)], TType::bytes()),
        "issubclass" => fn_t(
            vec![p("cls", TType::Unknown, false), p("info", TType::Unknown, false)],
            TType::bool(),
        ),
        _ if EXCEPTION_NAMES.contains(&name) =>
        {
            let init = FuncType
            {
                params: vec![p("self", TType::Unknown, false), p("*args", TType::Unknown, true)],
                ret: Box::new(TType::none()),
                type_params: Vec::new(),
            };
            let bases = if name != "Exception" { vec!["Exception".to_string()] } else { Vec::new() };
            TType::Class(ClassType
            {
                name: name.to_string(),
                attrs: Vec::new(),
                methods: vec![("__init__".to_string(), init)],
                bases,
                type_params: Vec::new(),
                private_methods: BTreeSet::new(),
            })
        }
        _ => return None,
    };
    Some(ty)
}

/// Resolve a runtime type expression (used in `isinstance` or `match`) into a `TType`.
pub fn resolve_type_expr(expr: &Expr, ctx: &CheckContext) -> Option<TType>
{
    match &expr.kind
    {
        ExprKind::NoneLit => Some(TType::none()),
        ExprKind::Tuple(elts) =>
        {
            let mut parts = Vec::with_capacity(elts.len());
            for e in elts { parts.push(resolve_type_expr(e, ctx)?); }
            Some(make_union(parts))
        }
        ExprKind::Binary { op: BinOp::BitOr, left, right } =>
        {
            let lt = resolve_type_expr(left, ctx)?;
            let rt = resolve_type_expr(right, ctx)?;
            Some(make_union(vec![lt, rt]))
        }
        ExprKind::Name(id) => match id.as_str()
        {
            "int" => Some(TType::int()),
            "float" => Some(TType::float()),
            "str" => Some(TType::str()),
            "bool" => Some(TType::bool()),
            "bytes" => Some(TType::bytes()),
            "list" => Some(TType::List(Box::new(TType::Unknown))),
            "set" => Some(TType::Set(Box::new(TType::Unknown))),
            "dict" => Some(TType::Dict(Box::new(TType::Unknown), Box::new(TType::Unknown))),
            "tuple" => Some(TType::Tuple { elems: vec![TType::Unknown], variadic: true }),
            _ =>
            {
                if let Some(t) = ctx.type_env.get(id) { return Some(resolve_type(t, &ctx.type_env)); }
                if EXCEPTION_NAMES.contains(&id.as_str()) { return lookup_builtin_value(id); }
                None
            }
        },
        _ => None,
    }
}

/// Strip leading `'self'` or `'cls'` parameter from a bound method signature.
pub fn strip_self(fn_t: &FuncType) -> FuncType
{
    if let Some(first) = fn_t.params.first()
    {
        if first.name == "self" || first.name == "cls"
        {
            return FuncType
            {
                params: fn_t.params[1..].to_vec(),
                ret: fn_t.ret.clone(),
                type_params: fn_t.type_params.clone(),
            };
        }
    }
    fn_t.clone()
}

/// Return `true` if `ty` is `None` or a `Union` containing `None`.
pub(crate) fn is_possibly_none(ty: &TType) -> bool
{
    matches!(ty, TType::Primitive(Primitive::None))
        || matches!(ty, TType::Union(ms) if ms.iter().any(|m| matches!(m, TType::Primitive(Primitive::None))))
}
