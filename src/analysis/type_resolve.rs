//! Resolution of parsed `TypeNode` ASTs into concrete static `TType` values.

use std::collections::BTreeSet;

use crate::analysis::_import_bind::resolve_module_type;
use crate::analysis::type_subst::instantiate_generic;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::TypeNode;
use crate::syntax::token::Span;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{make_union, FieldSpec, FuncType, ParamType, TType, TypedDictShape};

fn lookup_primitive(name: &str) -> Option<TType>
{
    match name
    {
        "int" => Some(TType::int()),
        "float" => Some(TType::float()),
        "str" => Some(TType::str()),
        "bool" => Some(TType::bool()),
        "bytes" => Some(TType::bytes()),
        "None" => Some(TType::none()),
        "unknown" => Some(TType::Unknown),
        "never" | "Never" | "typing.Never" | "NoReturn" | "typing.NoReturn" => Some(TType::Never),
        _ => None,
    }
}

fn resolve_list(
    nodes: &[TypeNode],
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
    type_params: &BTreeSet<String>,
) -> Vec<TType>
{
    nodes.iter().map(|n| resolve_type_node(n, type_env, diagnostics, filename, type_params, None)).collect()
}

/// Resolve a parsed `TypeNode` AST into a concrete static `TType`.
pub fn resolve_type_node(
    node: &TypeNode,
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
    type_params: &BTreeSet<String>,
    alias_name: Option<&str>,
) -> TType
{
    match node
    {
        TypeNode::Literal { value, .. } => TType::Literal(value.clone()),
        TypeNode::Ellipsis { span, .. } =>
        {
            err(diagnostics, filename, *span, "Unexpected '...' in type".into());
            TType::Unknown
        }
        TypeNode::Union { members, .. } => make_union(resolve_list(members, type_env, diagnostics, filename, type_params)),
        TypeNode::DictShape { fields, .. } =>
        {
            let fs = fields.iter().map(|f|
            {
                let ft = resolve_type_node(&f.type_node, type_env, diagnostics, filename, type_params, None);
                FieldSpec::new(f.key.clone(), ft, f.required, false)
            }).collect();
            TType::TypedDict(TypedDictShape { name: alias_name.map(str::to_string), fields: fs })
        }
        TypeNode::Callable { params, ret, .. } =>
        {
            let ps = if params.len() == 1 && matches!(params[0], TypeNode::Ellipsis { .. })
            {
                vec![ParamType { name: "*args".into(), ty: TType::Unknown, has_default: true }]
            }
            else
            {
                resolve_list(params, type_env, diagnostics, filename, type_params)
                    .into_iter()
                    .enumerate()
                    .map(|(i, ty)| ParamType { name: format!("p{i}"), ty, has_default: false })
                    .collect()
            };
            let rt = resolve_type_node(ret, type_env, diagnostics, filename, type_params, None);
            TType::Func(FuncType { params: ps, ret: Box::new(rt), type_params: Vec::new() })
        }
        TypeNode::Named { name, args, span, .. } =>
        {
            resolve_named(name, args, *span, type_env, diagnostics, filename, type_params)
        }
    }
}

fn resolve_named(
    name: &str,
    args: &[TypeNode],
    span: Span,
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
    type_params: &BTreeSet<String>,
) -> TType
{
    if type_params.contains(name)
    {
        if !args.is_empty()
        {
            err(diagnostics, filename, span, format!("Type parameter '{name}' does not take arguments"));
            return TType::Unknown;
        }
        return TType::TypeVar { name: name.to_string(), bound: None };
    }
    if let Some(prim) = lookup_primitive(name)
    {
        if !args.is_empty() { err(diagnostics, filename, span, format!("Type '{name}' does not accept type arguments")); }
        return prim;
    }
    if matches!(name, "list" | "typing.List" | "set" | "typing.Set")
    {
        if args.len() != 1
        {
            err(diagnostics, filename, span, format!("{name} requires exactly 1 type argument"));
            return TType::Unknown;
        }
        let elem = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
        return if matches!(name, "list" | "typing.List") { TType::List(Box::new(elem)) } else { TType::Set(Box::new(elem)) };
    }
    if matches!(name, "dict" | "typing.Dict")
    {
        if args.len() != 2
        {
            err(diagnostics, filename, span, format!("{name} requires exactly 2 type arguments"));
            return TType::Unknown;
        }
        let k = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
        let v = resolve_type_node(&args[1], type_env, diagnostics, filename, type_params, None);
        return TType::Dict(Box::new(k), Box::new(v));
    }
    if matches!(name, "tuple" | "typing.Tuple")
    {
        if args.len() == 2 && matches!(args[1], TypeNode::Ellipsis { .. })
        {
            let elem = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
            return TType::Tuple { elems: vec![elem], variadic: true };
        }
        let elems = resolve_list(args, type_env, diagnostics, filename, type_params);
        return TType::Tuple { elems, variadic: false };
    }
    if matches!(name, "Union" | "typing.Union")
    {
        if args.is_empty()
        {
            err(diagnostics, filename, span, "Union requires at least 1 type argument".into());
            return TType::Unknown;
        }
        return make_union(resolve_list(args, type_env, diagnostics, filename, type_params));
    }
    if matches!(name, "Optional" | "typing.Optional")
    {
        if args.len() != 1
        {
            err(diagnostics, filename, span, "Optional requires exactly 1 type argument".into());
            return TType::Unknown;
        }
        let inner = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
        return make_union(vec![inner, TType::none()]);
    }
    if let Some(target) = type_env.get(name)
    {
        if matches!(target, TType::TypeRef(_)) { return target.clone(); }
        if !args.is_empty()
        {
            let r_args = resolve_list(args, type_env, diagnostics, filename, type_params);
            return instantiate_generic(target, &r_args, diagnostics, filename, name, span);
        }
        return target.clone();
    }
    if name.contains('.')
    {
        if let Some(mod_t) = resolve_module_type(name, args, span, type_env, diagnostics, filename, type_params)
        {
            return mod_t;
        }
    }
    err(diagnostics, filename, span, format!("Unknown type '{name}'"));
    TType::Unknown
}

fn err(diagnostics: &mut Vec<Diagnostic>, filename: &str, span: Span, msg: String)
{
    diagnostics.push(Diagnostic::error(filename, span.line, span.col, "TY102", msg));
}
