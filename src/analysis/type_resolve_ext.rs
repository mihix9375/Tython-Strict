//! Extended generic, async/generator, legacy `typing`, and `ParamSpec` type resolution (`#278`, `#285`, `#286`).

use std::collections::BTreeSet;

use crate::analysis::builtins::is_hashable;
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::TypeNode;
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{make_union, FuncType, ParamKind, ParamType, TType};

fn strip_prefix(name: &str) -> &str
{
    ["typing.", "collections.abc.", "typing_extensions."].iter().find_map(|p| name.strip_prefix(p)).unwrap_or(name)
}

fn err(diagnostics: &mut Vec<Diagnostic>, filename: &str, span: Span, msg: String)
{
    diagnostics.push(Diagnostic::error_span(filename, span, "TY102", msg));
}

/// Resolve `Callable[P, R]` / `Callable[Concatenate[A, ..., P], R]` / `Callable[[...], R]`.
pub(crate) fn resolve_callable_node(
    params: &[TypeNode], ret: &TypeNode, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &BTreeSet<String>,
) -> TType
{
    let rt = resolve_type_node(ret, type_env, diagnostics, filename, type_params, None);
    let any_params = params.len() == 1 && matches!(params[0], TypeNode::Ellipsis { .. });
    if any_params
    {
        return TType::Func(FuncType { params: Vec::new(), ret: Box::new(rt), type_params: Vec::new(), is_async: false, any_params: true, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() });
    }
    if params.len() == 1
    {
        if let TypeNode::Named { name, args, span, .. } = &params[0]
        {
            if strip_prefix(name) == "Concatenate"
            {
                if args.len() < 2
                {
                    err(diagnostics, filename, *span, "Concatenate requires at least 1 param and a ParamSpec".into());
                    return TType::Error;
                }
                let ps_name = match args.last() { Some(TypeNode::Named { name: pn, .. }) => pn.clone(), _ => { err(diagnostics, filename, *span, "Last argument of Concatenate must be a ParamSpec".into()); return TType::Error; } };
                let lead: Vec<ParamType> = args[..args.len() - 1].iter().enumerate().map(|(i, a)|
                {
                    let ty = resolve_type_node(a, type_env, diagnostics, filename, type_params, None);
                    ParamType::with_kind(format!("p{i}"), ty, false, ParamKind::PosOnly)
                }).collect();
                return TType::Func(FuncType { params: lead, ret: Box::new(rt), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: Some(ps_name), tp_bounds: Vec::new() });
            }
            if args.is_empty() && matches!(type_env.get(name), Some(TType::TypeVar { name: n, .. }) if n.starts_with("__ps::"))
            {
                return TType::Func(FuncType { params: Vec::new(), ret: Box::new(rt), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: Some(name.clone()), tp_bounds: Vec::new() });
            }
        }
    }
    let ps = params.iter().enumerate().map(|(i, n)|
    {
        let ty = resolve_type_node(n, type_env, diagnostics, filename, type_params, None);
        ParamType::with_kind(format!("p{i}"), ty, false, ParamKind::PosOnly)
    }).collect();
    TType::Func(FuncType::simple(ps, rt))
}

/// Resolve `typing` wrapper/legacy names, `Generator`, `AsyncIterator`, `Coroutine`, and `P.args`/`P.kwargs`.
pub(crate) fn resolve_ext_named(
    name: &str, args: &[TypeNode], span: Span, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &BTreeSet<String>,
) -> Option<TType>
{
    if let Some((head, attr)) = name.split_once('.')
    {
        if matches!(attr, "args" | "kwargs") && matches!(type_env.get(head), Some(TType::TypeVar { name: n, .. }) if n.starts_with("__ps::"))
        {
            return Some(TType::TypeVar { name: format!("{head}.{attr}"), bound: None });
        }
    }
    let s = strip_prefix(name);
    if matches!(s, "TypeGuard" | "TypeIs")
    {
        if args.len() != 1 { err(diagnostics, filename, span, format!("{name} requires exactly 1 type argument")); return Some(TType::Error); }
        let inner = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
        return Some(if s == "TypeGuard" { TType::TypeGuard(Box::new(inner)) } else { TType::TypeIs(Box::new(inner)) });
    }
    if matches!(s, "LiteralString") { return Some(TType::str()); }
    if matches!(s, "AnyStr") { return Some(make_union(vec![TType::str(), TType::bytes()])); }
    if matches!(s, "TypeAlias") { return Some(TType::Unknown); }
    if matches!(s, "Final" | "ClassVar" | "Required" | "NotRequired" | "ReadOnly")
    {
        if args.is_empty() { return Some(TType::Unknown); }
        if args.len() != 1 { err(diagnostics, filename, span, format!("{name} requires at most 1 type argument")); return Some(TType::Error); }
        return Some(resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None));
    }
    if matches!(s, "Generator" | "AsyncGenerator" | "Coroutine")
    {
        let r_args: Vec<TType> = args.iter().map(|a| resolve_type_node(a, type_env, diagnostics, filename, type_params, None)).collect();
        return match s
        {
            "Generator" => match r_args.len()
            {
                1 => Some(TType::Generator(Box::new((r_args[0].clone(), TType::none(), TType::none())))),
                3 => Some(TType::Generator(Box::new((r_args[0].clone(), r_args[1].clone(), r_args[2].clone())))),
                _ => { err(diagnostics, filename, span, format!("{name} requires 1 or 3 type arguments")); Some(TType::Error) }
            },
            "AsyncGenerator" => match r_args.len()
            {
                1 => Some(TType::AsyncGenerator(Box::new((r_args[0].clone(), TType::none())))),
                2 => Some(TType::AsyncGenerator(Box::new((r_args[0].clone(), r_args[1].clone())))),
                _ => { err(diagnostics, filename, span, format!("{name} requires 1 or 2 type arguments")); Some(TType::Error) }
            },
            _ => match r_args.len()
            {
                3 => Some(TType::Awaitable(Box::new(r_args[2].clone()))),
                _ => { err(diagnostics, filename, span, format!("{name} requires 3 type arguments")); Some(TType::Error) }
            },
        };
    }
    if matches!(s, "IO" | "TextIO" | "BinaryIO" | "Pattern" | "Match" | "Deque" | "DefaultDict" | "Counter" | "OrderedDict")
    {
        return Some(match s
        {
            "TextIO" => TType::Class(crate::analysis::modules::stdlib::builder::file_io_class()),
            "BinaryIO" => TType::Class(crate::analysis::modules::stdlib::builder::binary_file_io_class()),
            "DefaultDict" | "OrderedDict" if args.len() == 2 => TType::Dict(
                Box::new(resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None)),
                Box::new(resolve_type_node(&args[1], type_env, diagnostics, filename, type_params, None)),
            ),
            "Deque" if args.len() == 1 => TType::List(Box::new(resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None))),
            "Counter" if args.len() == 1 => TType::Dict(Box::new(resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None)), Box::new(TType::int())),
            _ => TType::Unknown,
        });
    }
    resolve_unary_generic(name, args, span, type_env, diagnostics, filename, type_params)
}

fn resolve_unary_generic(
    name: &str, args: &[TypeNode], span: Span, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &BTreeSet<String>,
) -> Option<TType>
{
    let s = strip_prefix(name);
    let is_unary = matches!(
        s,
        "list" | "List" | "set" | "Set" | "frozenset" | "FrozenSet" | "type" | "Type"
        | "Sequence" | "MutableSequence" | "AbstractSet" | "MutableSet"
        | "Iterable" | "Iterator" | "AsyncIterable" | "AsyncIterator"
        | "DictView" | "Awaitable"
    );
    if !is_unary { return None; }
    if args.is_empty()
    {
        return Some(match s
        {
            "list" | "List" | "MutableSequence" => TType::List(Box::new(TType::Unknown)),
            "set" | "Set" | "frozenset" | "FrozenSet" | "AbstractSet" | "MutableSet" => TType::Set(Box::new(TType::Unknown)),
            "Sequence" => TType::Sequence(Box::new(TType::Unknown)),
            "Iterable" | "DictView" => TType::Iterable(Box::new(TType::Unknown)),
            "Iterator" => TType::Iterator(Box::new(TType::Unknown)),
            "AsyncIterable" => TType::AsyncIterable(Box::new(TType::Unknown)),
            "AsyncIterator" => TType::AsyncIterator(Box::new(TType::Unknown)),
            "type" | "Type" => TType::Type(Box::new(TType::Unknown)),
            _ => TType::Awaitable(Box::new(TType::Unknown)),
        });
    }
    if args.len() != 1 { err(diagnostics, filename, span, format!("{name} requires exactly 1 type argument")); return Some(TType::Error); }
    let elem = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
    if matches!(s, "set" | "Set" | "frozenset" | "FrozenSet" | "MutableSet") && !is_hashable(&elem, type_env)
    {
        diagnostics.push(Diagnostic::error_span(filename, span, "TY204", format!("Set element type '{}' is not hashable", format_type(&elem))));
    }
    Some(match s
    {
        "list" | "List" | "MutableSequence" => TType::List(Box::new(elem)),
        "set" | "Set" | "frozenset" | "FrozenSet" | "AbstractSet" | "MutableSet" => TType::Set(Box::new(elem)),
        "type" | "Type" => TType::Type(Box::new(elem)),
        "Sequence" => TType::Sequence(Box::new(elem)),
        "Iterable" => TType::Iterable(Box::new(elem)),
        "Iterator" => TType::Iterator(Box::new(elem)),
        "AsyncIterable" => TType::AsyncIterable(Box::new(elem)),
        "AsyncIterator" => TType::AsyncIterator(Box::new(elem)),
        "DictView" => TType::DictView(Box::new(elem)),
        _ => TType::Awaitable(Box::new(elem)),
    })
}
