//! Resolution of parsed `TypeNode` ASTs into concrete static `TType` values.

use std::collections::BTreeSet;

use crate::analysis::modules::import_bind::resolve_module_type;
use crate::analysis::builtins::{exception_class_type, is_hashable, EXCEPTION_NAMES};
use crate::analysis::type_subst::instantiate_generic;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::TypeNode;
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{
    make_union, FieldSpec, FuncType, ParamKind, ParamType, TType, TypedDictShape,
};

fn lookup_primitive(name: &str) -> Option<TType>
{
    match name
    {
        "int" => Some(TType::int()), "float" => Some(TType::float()), "complex" => Some(TType::complex()), "str" => Some(TType::str()),
        "slice" => Some(crate::analysis::builtins_types::slice_class_type()),
        "EllipsisType" | "types.EllipsisType" => Some(crate::analysis::builtins_types::ellipsis_class_type()),
        "bool" => Some(TType::bool()), "bytes" => Some(TType::bytes()), "None" => Some(TType::none()),
        "range" => Some(TType::Range), "unknown" => Some(TType::Unknown), "object" => Some(TType::TypeRef("object".to_string())),
        "never" | "Never" | "typing.Never" | "NoReturn" | "typing.NoReturn" => Some(TType::Never),
        _ => None,
    }
}

fn resolve_list(
    nodes: &[TypeNode], type_env: &TypeEnv, diagnostics: &mut Vec<Diagnostic>,
    filename: &str, type_params: &BTreeSet<String>,
) -> Vec<TType>
{
    nodes.iter().map(|n| resolve_type_node(n, type_env, diagnostics, filename, type_params, None)).collect()
}

/// Resolve a parsed `TypeNode` AST into a concrete static `TType`.
pub fn resolve_type_node(
    node: &TypeNode, type_env: &TypeEnv, diagnostics: &mut Vec<Diagnostic>,
    filename: &str, type_params: &BTreeSet<String>, alias_name: Option<&str>,
) -> TType
{
    match node
    {
        TypeNode::Literal { value, .. } => TType::Literal(value.clone()),
        TypeNode::Annotated { inner, .. } => resolve_type_node(inner, type_env, diagnostics, filename, type_params, alias_name),
        TypeNode::Ellipsis { span, .. } => { err(diagnostics, filename, *span, "Unexpected '...' in type".into()); TType::Error }
        TypeNode::EmptyTuple { .. } => TType::Tuple { elems: Vec::new(), variadic: false },
        TypeNode::Union { members, .. } => make_union(resolve_list(members, type_env, diagnostics, filename, type_params)),
        TypeNode::DictShape { fields, .. } =>
        {
            let fs = fields.iter().map(|f| FieldSpec::new(
                f.key.clone(), resolve_type_node(&f.type_node, type_env, diagnostics, filename, type_params, None), f.required, false,
            )).collect();
            TType::TypedDict(TypedDictShape { name: alias_name.map(str::to_string), fields: fs })
        }
        TypeNode::Callable { params, ret, .. } =>
        {
            let any_params = params.len() == 1 && matches!(params[0], TypeNode::Ellipsis { .. });
            let ps = if any_params { Vec::new() }
            else
            {
                resolve_list(params, type_env, diagnostics, filename, type_params).into_iter().enumerate()
                    .map(|(i, ty)| ParamType::with_kind(format!("p{i}"), ty, false, ParamKind::PosOnly)).collect()
            };
            let rt = resolve_type_node(ret, type_env, diagnostics, filename, type_params, None);
            TType::Func(FuncType { params: ps, ret: Box::new(rt), type_params: Vec::new(), is_async: false, any_params, is_lru_wrapped: false, orderable_tps: Vec::new() })
        }
        TypeNode::Named { name, args, span, .. } => resolve_named(name, args, *span, type_env, diagnostics, filename, type_params),
    }
}

/// Return `true` if `name` refers to an imported `dataclasses.<marker>` (`KW_ONLY` / `InitVar`) (`#229`).
pub(crate) fn is_imported_dc_marker(name: &str, marker: &str, env: &TypeEnv) -> bool
{
    if name == marker { return env.get(marker).is_some_and(|t| matches!(t, TType::TypeRef(r) if r == &format!("__dc_{marker}__"))); }
    name.split_once('.').is_some_and(|(m, a)| a == marker && matches!(env.get(m), Some(TType::Module(md)) if md.name == "dataclasses"))
}

fn resolve_named(
    name: &str, args: &[TypeNode], span: Span, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &BTreeSet<String>,
) -> TType
{
    if type_params.contains(name)
    {
        if !args.is_empty() { err(diagnostics, filename, span, format!("Type parameter '{name}' does not take arguments")); return TType::Error; }
        return TType::TypeVar { name: name.to_string(), bound: None };
    }
    if matches!(name, "Self" | "typing.Self")
    {
        if !args.is_empty() { err(diagnostics, filename, span, "Self does not take type arguments".into()); }
        if let Some(st) = type_env.get("Self") { return st.clone(); }
        err(diagnostics, filename, span, "Unknown type 'Self'".into()); return TType::Error;
    }
    if is_imported_dc_marker(name, "KW_ONLY", type_env)
    {
        if !args.is_empty() { err(diagnostics, filename, span, "KW_ONLY does not take type arguments".into()); }
        return TType::Unknown;
    }
    if is_imported_dc_marker(name, "InitVar", type_env)
    {
        if args.len() != 1 { err(diagnostics, filename, span, "InitVar requires exactly 1 type argument".into()); return TType::Error; }
        return resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
    }
    if let Some(prim) = lookup_primitive(name)
    {
        if !args.is_empty() { err(diagnostics, filename, span, format!("Type '{name}' does not accept type arguments")); }
        return prim;
    }
    if let Some(u) = resolve_unary_generic(name, args, span, type_env, diagnostics, filename, type_params) { return u; }
    if matches!(name, "dict" | "typing.Dict" | "Mapping" | "typing.Mapping" | "collections.abc.Mapping")
    {
        if args.len() != 2 { err(diagnostics, filename, span, format!("{name} requires exactly 2 type arguments")); return TType::Error; }
        let (k, v) = (resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None), resolve_type_node(&args[1], type_env, diagnostics, filename, type_params, None));
        if matches!(name, "dict" | "typing.Dict") { if !is_hashable(&k, type_env) { diagnostics.push(Diagnostic::error_span(filename, span, "TY204", format!("Dict key type '{}' is not hashable", format_type(&k)))); } return TType::Dict(Box::new(k), Box::new(v)); }
        return TType::Mapping(Box::new((k, v)));
    }
    if matches!(name, "tuple" | "typing.Tuple")
    {
        if args.len() == 2 && matches!(args[1], TypeNode::Ellipsis { .. }) { return TType::Tuple { elems: vec![resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None)], variadic: true }; }
        return TType::Tuple { elems: resolve_list(args, type_env, diagnostics, filename, type_params), variadic: false };
    }
    if matches!(name, "Union" | "typing.Union")
    {
        if args.is_empty() { err(diagnostics, filename, span, "Union requires at least 1 type argument".into()); return TType::Error; }
        return make_union(resolve_list(args, type_env, diagnostics, filename, type_params));
    }
    if matches!(name, "Optional" | "typing.Optional")
    {
        if args.len() != 1 { err(diagnostics, filename, span, "Optional requires exactly 1 type argument".into()); return TType::Error; }
        return make_union(vec![resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None), TType::none()]);
    }
    if let Some(target) = type_env.get(name)
    {
        let r_args = if !args.is_empty() { resolve_list(args, type_env, diagnostics, filename, type_params) } else { Vec::new() };
        if let TType::TypeRef(ref_id) = target
        {
            if !r_args.is_empty() { return TType::GenericRef(Box::new((ref_id.clone(), r_args))); }
            return target.clone();
        }
        if !r_args.is_empty() { return instantiate_generic(target, &r_args, diagnostics, filename, name, span); }
        return target.clone();
    }
    if EXCEPTION_NAMES.contains(&name)
    {
        if !args.is_empty() { err(diagnostics, filename, span, format!("Type '{name}' does not accept type arguments")); }
        return exception_class_type(name);
    }
    if name.contains('.')
    {
        if let Some(mod_t) = resolve_module_type(name, args, span, type_env, diagnostics, filename, type_params) { return mod_t; }
        if let Some(nested) = crate::analysis::decls::init_fields::lookup_nested_class_in_env(name, type_env)
        {
            let r_args = if !args.is_empty() { resolve_list(args, type_env, diagnostics, filename, type_params) } else { Vec::new() };
            return if !r_args.is_empty() { instantiate_generic(&nested, &r_args, diagnostics, filename, name, span) } else { nested };
        }
    }
    err(diagnostics, filename, span, format!("Unknown type '{name}'"));
    TType::Error
}

fn resolve_unary_generic(
    name: &str, args: &[TypeNode], span: Span, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &BTreeSet<String>,
) -> Option<TType>
{
    let is_unary = matches!(
        name,
        "list" | "typing.List" | "set" | "typing.Set" | "type" | "typing.Type"
        | "Sequence" | "typing.Sequence" | "collections.abc.Sequence"
        | "Iterable" | "typing.Iterable" | "collections.abc.Iterable"
        | "Iterator" | "typing.Iterator" | "collections.abc.Iterator"
        | "DictView" | "Awaitable" | "typing.Awaitable" | "collections.abc.Awaitable"
    );
    if !is_unary { return None; }
    if args.len() != 1 { err(diagnostics, filename, span, format!("{name} requires exactly 1 type argument")); return Some(TType::Error); }
    let elem = resolve_type_node(&args[0], type_env, diagnostics, filename, type_params, None);
    if matches!(name, "set" | "typing.Set") && !is_hashable(&elem, type_env)
    {
        diagnostics.push(Diagnostic::error_span(filename, span, "TY204", format!("Set element type '{}' is not hashable", format_type(&elem))));
    }
    Some(match name
    {
        "list" | "typing.List" => TType::List(Box::new(elem)),
        "set" | "typing.Set" => TType::Set(Box::new(elem)),
        "type" | "typing.Type" => TType::Type(Box::new(elem)),
        "Sequence" | "typing.Sequence" | "collections.abc.Sequence" => TType::Sequence(Box::new(elem)),
        "Iterable" | "typing.Iterable" | "collections.abc.Iterable" => TType::Iterable(Box::new(elem)),
        "Iterator" | "typing.Iterator" | "collections.abc.Iterator" => TType::Iterator(Box::new(elem)),
        "DictView" => TType::DictView(Box::new(elem)),
        _ => TType::Awaitable(Box::new(elem)),
    })
}

fn err(diagnostics: &mut Vec<Diagnostic>, filename: &str, span: Span, msg: String) { diagnostics.push(Diagnostic::error_span(filename, span, "TY102", msg)); }
