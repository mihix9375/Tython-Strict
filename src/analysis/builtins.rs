//! Built-in functions, exception types, hashability, and runtime type expressions.

use std::collections::BTreeSet;

use crate::analysis::expr::methods_scalar::lookup_extra_builtin;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{BinOp, Expr, ExprKind};
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FuncType, ParamKind, ParamType, TType};

pub use crate::analysis::builtins_types::exception_group_type;
pub use crate::analysis::expr::attr::resolve_attribute;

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
    "BaseException", "Exception", "ArithmeticError", "OverflowError", "ZeroDivisionError",
    "FloatingPointError", "LookupError", "IndexError", "KeyError", "NameError",
    "UnboundLocalError", "AttributeError", "RuntimeError", "NotImplementedError",
    "RecursionError", "TypeError", "ValueError", "UnicodeError", "UnicodeDecodeError",
    "UnicodeEncodeError", "OSError", "FileNotFoundError", "PermissionError",
    "TimeoutError", "ImportError", "ModuleNotFoundError", "AssertionError",
    "StopIteration", "StopAsyncIteration", "EOFError", "MemoryError", "SyntaxError", "IndentationError",
    "KeyboardInterrupt", "SystemExit", "Warning", "DeprecationWarning", "UserWarning",
    "BaseExceptionGroup", "ExceptionGroup",
];

fn p(name: &str, ty: TType, has_default: bool) -> ParamType { ParamType::new(name, ty, has_default) }
fn va(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::VarArgs) }
fn ko(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwOnly) }
fn fn_t(params: Vec<ParamType>, ret: TType) -> TType { TType::Func(FuncType::simple(params, ret)) }

fn exception_parent(name: &str) -> Option<&'static str>
{
    match name
    {
        "BaseException" => None,
        "KeyboardInterrupt" | "SystemExit" | "Exception" | "BaseExceptionGroup" => Some("BaseException"),
        "ExceptionGroup" => Some("BaseExceptionGroup"),
        "OverflowError" | "ZeroDivisionError" | "FloatingPointError" => Some("ArithmeticError"),
        "IndexError" | "KeyError" => Some("LookupError"),
        "UnboundLocalError" => Some("NameError"),
        "NotImplementedError" | "RecursionError" => Some("RuntimeError"),
        "UnicodeDecodeError" | "UnicodeEncodeError" => Some("UnicodeError"),
        "UnicodeError" => Some("ValueError"),
        "FileNotFoundError" | "PermissionError" | "TimeoutError" => Some("OSError"),
        "ModuleNotFoundError" => Some("ImportError"),
        "IndentationError" => Some("SyntaxError"),
        "DeprecationWarning" | "UserWarning" => Some("Warning"),
        _ => Some("Exception"),
    }
}

/// Construct the `TType::Class` representation for a built-in exception name.
pub fn exception_class_type(name: &str) -> TType
{
    if matches!(name, "BaseExceptionGroup" | "ExceptionGroup") { return crate::analysis::builtins_types::mk_exc_group(name, TType::TypeVar { name: "E".into(), bound: None }, true); }
    let init = FuncType::simple(vec![p("self", TType::Unknown, false), va("args", TType::Unknown)], TType::none());
    let bases = exception_parent(name).map(|b| vec![b.to_string()]).unwrap_or_default();
    let base_types = exception_parent(name).into_iter().map(exception_class_type).collect();
    let mut attrs = vec![crate::types::typesys::FieldSpec::new("args", TType::Tuple { elems: vec![TType::Unknown], variadic: true }, true, false)];
    if name == "StopIteration" { attrs.push(crate::types::typesys::FieldSpec::new("value", TType::Unknown, true, false)); }
    TType::Class(ClassType
    {
        def_id: format!("builtin::{name}"), name: name.to_string(), attrs, methods: vec![("__init__".to_string(), init)],
        bases, base_types, type_params: Vec::new(), type_args: Vec::new(), private_methods: BTreeSet::new(),
        properties: Vec::new(), static_methods: BTreeSet::new(), class_methods: BTreeSet::new(), is_frozen: false,
        is_dataclass: false, is_ordered: false, match_args: None, unsafe_hash: false, dc_eq: true,
        abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(), tp_defaults: Vec::new(), tp_bounds: Vec::new(), enum_members: None, is_enum_flag: false, is_newtype: false,
    })
}

/// Return the static type of a built-in value, function, or exception class.
pub fn lookup_builtin_value(name: &str) -> Option<TType>
{
    let ty = match name
    {
        "True" | "False" => TType::bool(),
        "None" => TType::none(),
        "Ellipsis" => crate::analysis::builtins_types::ellipsis_class_type(),
        "slice" => TType::Type(Box::new(crate::analysis::builtins_types::slice_class_type())),
        "complex" => fn_t(vec![p("real", make_union(vec![TType::complex(), TType::str()]), true), p("imag", TType::float(), true)], TType::complex()),
        "__name__" | "__file__" => TType::str(),
        "__package__" | "__doc__" => make_union(vec![TType::str(), TType::none()]),
        "abs" => fn_t(vec![p("x", TType::float(), false)], TType::float()),
        "round" => fn_t(vec![p("n", TType::float(), false), p("d", TType::int(), true)], TType::float()),
        "ord" => fn_t(vec![p("c", TType::str(), false)], TType::int()),
        "chr" => fn_t(vec![p("i", TType::int(), false)], TType::str()),
        "id" | "hash" => fn_t(vec![p("obj", TType::Unknown, false)], TType::int()),
        "repr" => fn_t(vec![p("obj", TType::Unknown, false)], TType::str()),
        "print" => fn_t(vec![va("args", TType::Unknown), ko("sep", TType::Union(vec![TType::str(), TType::none()])), ko("end", TType::Union(vec![TType::str(), TType::none()])), ko("file", make_union(vec![crate::analysis::modules::stdlib::builder::supports_write_iface(), TType::none()])), ko("flush", TType::bool())], TType::none()),
        "input" => fn_t(vec![p("prompt", TType::str(), true)], TType::str()),
        "int" => fn_t(vec![p("x", make_union(vec![TType::int(), TType::float(), TType::str(), TType::bool(), TType::bytes()]), true)], TType::int()),
        "float" => fn_t(vec![p("x", make_union(vec![TType::int(), TType::float(), TType::str(), TType::bool(), TType::bytes()]), true)], TType::float()),
        "str" => fn_t(vec![p("x", TType::Unknown, true)], TType::str()),
        "bool" => fn_t(vec![p("x", TType::Unknown, true)], TType::bool()),
        "bytes" => fn_t(vec![p("x", TType::Unknown, true)], TType::bytes()),
        _ if EXCEPTION_NAMES.contains(&name) => TType::Type(Box::new(exception_class_type(name))),
        _ => return lookup_extra_builtin(name),
    };
    Some(ty)
}

/// Return `true` if values of `ty` are hashable (valid as `dict` keys or `set` elements).
pub(crate) fn is_hashable(ty: &TType, env: &TypeEnv) -> bool
{
    crate::analysis::expr::runtime_checks::is_hashable_inner(ty, env, &mut BTreeSet::new())
}

/// Resolve a runtime type expression (used in `isinstance` or `match`) into a `TType`.
pub fn resolve_type_expr(expr: &Expr, ctx: &CheckContext) -> Option<TType>
{
    match &expr.kind
    {
        ExprKind::Tuple(elts) =>
        {
            let mut parts = Vec::with_capacity(elts.len());
            for e in elts { parts.push(resolve_type_expr(e, ctx)?); }
            Some(make_union(parts))
        }
        ExprKind::Binary { op: BinOp::BitOr, left, right } =>
        {
            Some(make_union(vec![resolve_type_expr(left, ctx)?, resolve_type_expr(right, ctx)?]))
        }
        ExprKind::Name(id) => match id.as_str()
        {
            "int" => Some(TType::int()), "float" => Some(TType::float()), "complex" => Some(TType::complex()), "str" => Some(TType::str()),
            "bool" => Some(TType::bool()), "bytes" => Some(TType::bytes()), "object" => Some(TType::Unknown),
            "slice" => Some(crate::analysis::builtins_types::slice_class_type()),
            "list" => Some(TType::List(Box::new(TType::Unknown))),
            "set" => Some(TType::Set(Box::new(TType::Unknown))),
            "dict" => Some(TType::Dict(Box::new(TType::Unknown), Box::new(TType::Unknown))),
            "tuple" => Some(TType::Tuple { elems: vec![TType::Unknown], variadic: true }),
            _ => resolve_named_runtime_type(id, ctx),
        },
        ExprKind::Attribute { value, attr } =>
        {
            if let Some(chain) = crate::analysis::modules::pyi::types::expr_chain(expr)
            {
                if let Some(nested) = crate::analysis::decls::init_fields::lookup_nested_class_in_env(&chain, &ctx.type_env) { return unwrap_class_runtime(&nested, &ctx.type_env); }
            }
            let ExprKind::Name(mname) = &value.kind else { return None; };
            let sym = ctx.scopes.lookup(ctx.scope, mname)?;
            match resolve_type(&sym.ty, &ctx.type_env)
            {
                TType::Module(m) => { if m.private_names.contains(attr) { return None; } let (_, ty) = m.types.iter().find(|(k, _)| k == attr).or_else(|| m.members.iter().find(|(k, _)| k == attr))?; unwrap_class_runtime(ty, &ctx.type_env) }
                TType::Type(inner) => match resolve_type(&inner, &ctx.type_env) { TType::Class(c) => unwrap_class_runtime(&c.attrs.iter().find(|a| a.name == *attr && a.is_class_var)?.ty, &ctx.type_env), _ => None },
                _ => None,
            }
        }
        _ => None,
    }
}

fn unwrap_class_runtime(ty: &TType, env: &TypeEnv) -> Option<TType>
{
    match resolve_type(ty, env)
    {
        TType::Class(c) if c.is_newtype => None,
        TType::Class(c) => Some(TType::Class(c)),
        TType::Type(inner) => unwrap_class_runtime(&inner, env),
        TType::Union(ms) if !ms.is_empty() =>
        {
            let mut out = Vec::with_capacity(ms.len());
            for m in &ms { out.push(unwrap_class_runtime(m, env)?); }
            Some(make_union(out))
        }
        _ => None,
    }
}

fn resolve_named_runtime_type(id: &str, ctx: &CheckContext) -> Option<TType>
{
    if let Some(sym) = ctx.scopes.lookup(ctx.scope, id) { return if matches!(sym.kind, SymbolKind::TypeAlias | SymbolKind::Interface) { None } else { unwrap_class_runtime(&sym.ty, &ctx.type_env) }; }
    if let Some(t) = ctx.type_env.get(id) { let res = resolve_type(t, &ctx.type_env); return (matches!(res, TType::Class(_)) || crate::types::_union_base::is_class_union(&res, &ctx.type_env)).then_some(res); }
    EXCEPTION_NAMES.contains(&id).then(|| exception_class_type(id))
}

/// Strip leading `'self'` or `'cls'` parameter from a bound method signature.
pub fn strip_self(fn_t: &FuncType) -> FuncType { strip_self_for(fn_t, false) }

pub(crate) use crate::types::query::is_possibly_none;
