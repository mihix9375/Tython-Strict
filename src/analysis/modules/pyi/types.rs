//! Type expression resolution helpers for `.pyi` stub files (including `Sequence`/`Mapping`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::type_subst::substitute_type_vars;
use crate::syntax::ast::{BinOp, Expr, ExprKind, SubscriptSlice, TypeNode, UnaryOp};
use crate::syntax::parse_type_str;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{
    make_union, FieldSpec, FuncType, LiteralVal, ParamKind, ParamType, TType, TypedDictShape,
};

const WRAPPER_BASES: &[&str] = &["Annotated", "Final", "ClassVar", "Required", "NotRequired"];

/// Strip `typing.`, `collections.abc.`, or `typing_extensions.` prefixes from a name.
pub(crate) fn strip_typing_prefix(name: &str) -> &str
{
    ["typing.", "collections.abc.", "typing_extensions."].iter().find_map(|p| name.strip_prefix(p)).unwrap_or(name)
}
/// Flatten a `Name` or `Attribute` expression into a dotted string.
pub(crate) fn expr_chain(expr: &Expr) -> Option<String>
{
    match &expr.kind { ExprKind::Name(id) => Some(id.clone()), ExprKind::Attribute { value, attr } => expr_chain(value).map(|h| format!("{h}.{attr}")), _ => None }
}
/// Return the stripped top-level name of a `TypeNode`.
pub(super) fn type_node_base_name(node: &TypeNode) -> String
{
    match node { TypeNode::Named { name, .. } => strip_typing_prefix(name).to_string(), _ => String::new() }
}

fn pyi_primitive(name: &str) -> Option<TType>
{
    match name
    {
        "int" => Some(TType::int()), "float" => Some(TType::float()), "complex" => Some(TType::complex()), "str" => Some(TType::str()),
        "slice" => Some(crate::analysis::builtins_types::slice_class_type()),
        "EllipsisType" | "types.EllipsisType" => Some(crate::analysis::builtins_types::ellipsis_class_type()),
        "bool" => Some(TType::bool()), "bytes" => Some(TType::bytes()), "None" => Some(TType::none()),
        "range" => Some(TType::Range), "Any" | "object" => Some(TType::Unknown), "Never" | "NoReturn" => Some(TType::Never),
        _ => None,
    }
}

fn resolve_pyi_list(nodes: &[TypeNode], env: &TypeEnv, tp: &BTreeSet<String>, st: Option<&TType>) -> Vec<TType>
{
    nodes.iter().map(|n| resolve_pyi_type_node(n, env, tp, st)).collect()
}

/// Resolve a parsed `TypeNode` from a `.pyi` stub into a `TType`.
pub(super) fn resolve_pyi_type_node(
    node: &TypeNode, type_env: &TypeEnv, type_params: &BTreeSet<String>, self_type: Option<&TType>,
) -> TType
{
    match node
    {
        TypeNode::Literal { value, .. } => TType::Literal(value.clone()),
        TypeNode::Union { members, .. } => make_union(resolve_pyi_list(members, type_env, type_params, self_type)),
        TypeNode::DictShape { fields, .. } =>
        {
            let fs = fields.iter().map(|f| FieldSpec::new(f.key.clone(), resolve_pyi_type_node(&f.type_node, type_env, type_params, self_type), f.required, false)).collect();
            TType::TypedDict(TypedDictShape { name: None, fields: fs })
        }
        TypeNode::Callable { params, ret, .. } =>
        {
            let any_params = params.len() == 1 && matches!(params[0], TypeNode::Ellipsis { .. });
            let ps = if any_params { Vec::new() }
            else
            {
                resolve_pyi_list(params, type_env, type_params, self_type).into_iter().enumerate()
                    .map(|(i, ty)| ParamType::with_kind(format!("p{i}"), ty, false, ParamKind::PosOnly)).collect()
            };
            let rt = resolve_pyi_type_node(ret, type_env, type_params, self_type);
            TType::Func(FuncType { params: ps, ret: Box::new(rt), type_params: Vec::new(), is_async: false, any_params, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() })
        }
        TypeNode::Annotated { inner, .. } => resolve_pyi_type_node(inner, type_env, type_params, self_type),
        TypeNode::Ellipsis { .. } => TType::Unknown,
        TypeNode::EmptyTuple { .. } => TType::Tuple { elems: Vec::new(), variadic: false },
        TypeNode::Named { name, args, .. } => resolve_pyi_named(name, args, type_env, type_params, self_type),
    }
}

fn resolve_pyi_named(raw_name: &str, args: &[TypeNode], type_env: &TypeEnv, type_params: &BTreeSet<String>, self_type: Option<&TType>) -> TType
{
    let name = strip_typing_prefix(raw_name);
    if args.is_empty()
    {
        if name == "Self" { return self_type.cloned().unwrap_or(TType::Unknown); }
        if type_params.contains(name) { return TType::TypeVar { name: name.to_string(), bound: None }; }
        if let Some(t) = pyi_primitive(name).or_else(|| type_env.get(name).cloned()) { return t; }
        if name.contains('.')
        {
            if let Some(n) = crate::analysis::decls::init_fields::lookup_nested_class_in_env(name, type_env) { return n; }
        if let Some((head, attr)) = name.split_once('.')
        {
            if let Some(TType::Module(m)) = type_env.get(head)
            {
                if let Some((_, t)) = m.types.iter().find(|(k, _)| k == attr) { return t.clone(); }
                if let Some((_, t)) = m.members.iter().find(|(k, _)| k == attr) { return match t { TType::Type(i) => (**i).clone(), o => o.clone() }; }
            }
        }
        }
        return TType::Unknown;
    }
    if WRAPPER_BASES.contains(&name) { return resolve_pyi_type_node(&args[0], type_env, type_params, self_type); }
    if args.len() == 1
    {
        let e = || Box::new(resolve_pyi_type_node(&args[0], type_env, type_params, self_type));
        match name
        {
            "list" | "List" => return TType::List(e()), "set" | "Set" => return TType::Set(e()), "Sequence" => return TType::Sequence(e()),
            "type" | "Type" => return TType::Type(e()), "Iterable" => return TType::Iterable(e()), "Iterator" => return TType::Iterator(e()),
            "DictView" => return TType::DictView(e()), "Awaitable" => return TType::Awaitable(e()), "Optional" => return make_union(vec![*e(), TType::none()]),
            _ => {}
        }
    }
    if args.len() == 2
    {
        let k = || Box::new(resolve_pyi_type_node(&args[0], type_env, type_params, self_type));
        let v = || Box::new(resolve_pyi_type_node(&args[1], type_env, type_params, self_type));
        match name { "dict" | "Dict" => return TType::Dict(k(), v()), "Mapping" | "MutableMapping" => return TType::Mapping(Box::new((*k(), *v()))), _ => {} }
    }
    if matches!(name, "tuple" | "Tuple")
    {
        if args.len() == 2 && matches!(args[1], TypeNode::Ellipsis { .. }) { return TType::Tuple { elems: vec![resolve_pyi_type_node(&args[0], type_env, type_params, self_type)], variadic: true }; }
        return TType::Tuple { elems: resolve_pyi_list(args, type_env, type_params, self_type), variadic: false };
    }
    if name == "Union" { return make_union(resolve_pyi_list(args, type_env, type_params, self_type)); }
    if let Some(target) = type_env.get(name)
    {
        let tp = match target { TType::Class(c) => &c.type_params, TType::Interface(i) => &i.type_params, _ => return target.clone() };
        if tp.len() == args.len()
        {
            let map: HashMap<String, TType> = tp.iter().cloned().zip(resolve_pyi_list(args, type_env, type_params, self_type)).collect();
            return substitute_type_vars(target, &map);
        }
        return target.clone();
    }
    TType::Unknown
}

/// Resolve an expression RHS of a `TypeAlias` annotation or functional `TypedDict` field in `.pyi`.
pub(super) fn resolve_pyi_expr(expr: &Expr, type_env: &TypeEnv, type_params: &BTreeSet<String>, self_type: Option<&TType>) -> TType
{
    match &expr.kind
    {
        ExprKind::NoneLit => TType::none(),
        ExprKind::Str(s) => parse_type_str(s, "<pyi>").map_or(TType::Unknown, |tn| resolve_pyi_type_node(&tn, type_env, type_params, self_type)),
        ExprKind::Binary { op: BinOp::BitOr, left, right } => make_union(vec![resolve_pyi_expr(left, type_env, type_params, self_type), resolve_pyi_expr(right, type_env, type_params, self_type)]),
        ExprKind::Name(_) | ExprKind::Attribute { .. } => resolve_pyi_named(&expr_chain(expr).unwrap_or_default(), &[], type_env, type_params, self_type),
        ExprKind::Subscript { value, slice } =>
        {
            let raw = expr_chain(value).unwrap_or_default();
            let head = strip_typing_prefix(&raw);
            if head == "Literal" { return resolve_pyi_literal_slice(slice); }
            let SubscriptSlice::Index(idx) = slice.as_ref() else { return TType::Unknown; };
            let items = match &idx.kind { ExprKind::Tuple(v) => v.as_slice(), _ => std::slice::from_ref(idx.as_ref()) };
            let args: Vec<TType> = items.iter().map(|e| resolve_pyi_expr(e, type_env, type_params, self_type)).collect();
            match (head, args.as_slice())
            {
                ("list" | "List", [e]) => TType::List(Box::new(e.clone())),
                ("set" | "Set", [e]) => TType::Set(Box::new(e.clone())),
                ("Sequence", [e]) => TType::Sequence(Box::new(e.clone())),
                ("dict" | "Dict", [k, v]) => TType::Dict(Box::new(k.clone()), Box::new(v.clone())),
                ("Mapping" | "MutableMapping", [k, v]) => TType::Mapping(Box::new((k.clone(), v.clone()))),
                ("Optional", [e]) => make_union(vec![e.clone(), TType::none()]),
                ("Union", _) => make_union(args),
                ("tuple" | "Tuple", _) => TType::Tuple { elems: args, variadic: false },
                _ => TType::Unknown,
            }
        }
        _ => TType::Unknown,
    }
}

fn resolve_pyi_literal_slice(slice: &SubscriptSlice) -> TType
{
    let SubscriptSlice::Index(idx_expr) = slice else { return TType::Unknown; };
    let items = match &idx_expr.kind { ExprKind::Tuple(v) => v.as_slice(), _ => std::slice::from_ref(idx_expr.as_ref()) };
    let mut lits = Vec::new();
    for item in items
    {
        match &item.kind
        {
            ExprKind::Bool(b) => lits.push(TType::Literal(LiteralVal::Bool(*b))),
            ExprKind::Int(n) => if let Ok(v) = n.parse::<i128>() { lits.push(TType::Literal(LiteralVal::Int(v))); },
            ExprKind::Unary { op: UnaryOp::Neg, operand } => if let ExprKind::Int(n) = &operand.kind
            {
                if let Ok(v) = format!("-{n}").parse::<i128>() { lits.push(TType::Literal(LiteralVal::Int(v))); }
            },
            ExprKind::Str(s) => lits.push(TType::Literal(LiteralVal::Str(s.clone()))),
            ExprKind::Bytes(b) => lits.push(TType::Literal(LiteralVal::Bytes(b.clone()))),
            _ => {}
        }
    }
    if lits.is_empty() { TType::Unknown } else { make_union(lits) }
}
