//! Type-node extraction, base-class resolution, and base type-arg validation (`#7`, `#169`).

use std::collections::BTreeSet;

use crate::analysis::builtins::{exception_class_type, lookup_builtin_value, EXCEPTION_NAMES};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::modules::import_bind::resolve_module_type;
use crate::analysis::modules::pyi::types::expr_chain;
use crate::analysis::scope::SymbolKind;
use crate::analysis::type_resolve::resolve_type_node;
use crate::analysis::type_subst::instantiate_generic;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{BinOp, Expr, ExprKind, SubscriptSlice, TypeNode};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{LiteralVal, TType};

/// Convert an expression AST node into a `TypeNode` when used inside a type/base position.
pub(crate) fn expr_to_type_node(e: &Expr) -> Option<TypeNode>
{
    let (id, span) = (e.id, e.span);
    match &e.kind
    {
        ExprKind::NoneLit => Some(TypeNode::Named { id, name: "None".into(), args: vec![], span }),
        ExprKind::Bool(b) => Some(TypeNode::Literal { id, value: LiteralVal::Bool(*b), span }),
        ExprKind::Str(s) => Some(TypeNode::Literal { id, value: LiteralVal::Str(s.clone()), span }),
        ExprKind::Int(n) => n.parse::<i128>().ok().map(|v| TypeNode::Literal { id, value: LiteralVal::Int(v), span }),
        ExprKind::Name(_) | ExprKind::Attribute { .. } => expr_chain(e).map(|name| TypeNode::Named { id, name, args: vec![], span }),
        ExprKind::Binary { op: BinOp::BitOr, left, right } => Some(TypeNode::Union { id, members: vec![expr_to_type_node(left)?, expr_to_type_node(right)?], span }),
        ExprKind::Subscript { value, slice } =>
        {
            let SubscriptSlice::Index(idx) = slice.as_ref() else { return None; };
            let args = match &idx.kind { ExprKind::Tuple(vs) => vs.iter().filter_map(expr_to_type_node).collect(), _ => vec![expr_to_type_node(idx)?] };
            Some(TypeNode::Named { id, name: expr_chain(value)?, args, span })
        }
        _ => None,
    }
}

fn is_defined_at_point(id: &str, ctx: &CheckContext) -> bool
{
    ctx.scopes.lookup_below(ctx.scope, ctx.scopes.root(), id).is_some() || ctx.runtime_defined.contains(id)
}

/// Reject self-refs or not-yet-defined types inside generic base class type arguments (`#169`).
fn check_base_type_arg_defined(cls_name: &str, tn: &TypeNode, tp_set: &BTreeSet<String>, span: Span, ctx: &mut CheckContext)
{
    match tn
    {
        TypeNode::Named { name, args, span: ns, .. } =>
        {
            let skip = matches!(name.as_str(), "int" | "float" | "str" | "bool" | "bytes" | "None" | "range" | "unknown" | "object" | "never" | "Never" | "NoReturn" | "list" | "dict" | "set" | "tuple" | "type" | "Union" | "Optional" | "Callable" | "Iterable" | "Iterator" | "Sequence" | "Mapping" | "Awaitable" | "Literal" | "Final" | "Any" | "Self")
                || tp_set.contains(name) || EXCEPTION_NAMES.contains(&name.as_str());
            if !skip
            {
                let root = name.split('.').next().unwrap_or(name);
                if name == cls_name { ctx.span_error(*ns, "TY202", format!("Class '{cls_name}' referenced before definition in base class type argument")); }
                else if ctx.scopes.lookup(ctx.scope, root).is_some() && !is_defined_at_point(root, ctx) { ctx.span_error(*ns, "TY202", format!("Type '{name}' referenced before definition in base class type argument")); }
            }
            for a in args { check_base_type_arg_defined(cls_name, a, tp_set, span, ctx); }
        }
        TypeNode::Union { members, .. } => for m in members { check_base_type_arg_defined(cls_name, m, tp_set, span, ctx); },
        TypeNode::Callable { params, ret, .. } => { for p in params { check_base_type_arg_defined(cls_name, p, tp_set, span, ctx); } check_base_type_arg_defined(cls_name, ret, tp_set, span, ctx); }
        TypeNode::DictShape { fields, .. } => for f in fields { check_base_type_arg_defined(cls_name, &f.type_node, tp_set, span, ctx); },
        TypeNode::Annotated { inner, .. } => check_base_type_arg_defined(cls_name, inner, tp_set, span, ctx),
        _ => {}
    }
}

/// Resolve base-class expressions into base names and instantiated `TType`s.
pub(super) fn resolve_class_bases(
    bases: &[Expr], env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str, tp: &BTreeSet<String>,
) -> (Vec<String>, Vec<TType>)
{
    let is_enum = bases.iter().any(|b| expr_chain(b).is_some_and(|c| crate::analysis::decls::enum_synth::enum_kind_of_name(&c).is_some()));
    let (mut names, mut tys) = (Vec::new(), Vec::new());
    for b in bases
    {
        match &b.kind
        {
        ExprKind::Name(id) if id != "Generic" =>
        {
            names.push(id.clone());
            if id == "object" { tys.push(TType::TypeRef("object".to_string())); }
            else if is_enum && matches!(id.as_str(), "str" | "int" | "float" | "bytes") { tys.push(match id.as_str() { "str" => TType::str(), "int" => TType::int(), "float" => TType::float(), _ => TType::bytes() }); }
            else if EXCEPTION_NAMES.contains(&id.as_str()) { tys.push(exception_class_type(id)); }
            else if let Some(t) = env.get(id) { tys.push(t.clone()); }
        }
        ExprKind::Attribute { .. } => if let Some(c) = expr_chain(b) { if !matches!(c.as_str(), "typing.Generic" | "typing.Protocol") { names.push(c.clone()); if let Some(t) = resolve_module_type(&c, &[], b.span, env, diags, filename, tp).or_else(|| crate::analysis::decls::init_fields::lookup_nested_class_in_env(&c, env)) { tys.push(t); } } },
            ExprKind::Subscript { value, slice } => if let Some(head) = expr_chain(value)
            {
                if matches!(head.as_str(), "Generic" | "typing.Generic") { continue; }
                names.push(head.clone());
                let arg_ns: Vec<TypeNode> = match slice.as_ref()
                {
                    SubscriptSlice::Index(idx) => match &idx.kind { ExprKind::Tuple(vs) => vs.iter().filter_map(expr_to_type_node).collect(), _ => expr_to_type_node(idx).into_iter().collect() },
                    SubscriptSlice::Slice { .. } => Vec::new(),
                };
                if head.contains('.') { if let Some(t) = resolve_module_type(&head, &arg_ns, b.span, env, diags, filename, tp) { tys.push(t); } }
                else if let Some(target) = env.get(&head)
                {
                    let ra: Vec<TType> = arg_ns.iter().map(|n| resolve_type_node(n, env, diags, filename, tp, None)).collect();
                    tys.push(instantiate_generic(target, &ra, diags, filename, &head, b.span));
                }
            },
            _ => {}
        }
    }
    (names, tys)
}

fn unwrap_base(ty: &TType, env: &TypeEnv) -> TType
{
    match resolve_type(ty, env)
    {
        TType::Type(inner) => resolve_type(&inner, env),
        TType::Union(ms) if !ms.is_empty() && ms.iter().all(|m| matches!(resolve_type(m, env), TType::Type(_))) =>
            crate::types::typesys::make_union(ms.into_iter().filter_map(|m| match resolve_type(&m, env) { TType::Type(i) => Some(resolve_type(&i, env)), _ => None }).collect()),
        other => other,
    }
}

/// Validate every base expression of a `ClassDef` (`#7`).
pub(crate) fn check_class_bases(cls_name: &str, cls_def_id: &str, bases: &[Expr], tp: &[String], ctx: &mut CheckContext)
{
    let tp_set: BTreeSet<String> = tp.iter().cloned().collect();
    let is_enum = bases.iter().any(|b| expr_chain(b).is_some_and(|c| crate::analysis::decls::enum_synth::enum_kind_of_name(&c).is_some()));
    for b in bases
    {
        match &b.kind
        {
            ExprKind::Name(id) => check_base_name(cls_name, cls_def_id, id, b.span, is_enum, ctx),
            ExprKind::Attribute { .. } => if let Some(chain) = expr_chain(b) { if !matches!(chain.as_str(), "typing.Generic" | "typing.Protocol") { check_dotted_base(cls_name, cls_def_id, &chain, b.span, ctx); } } else { check_expr(b, ctx, None); ctx.span_error(b.span, "TY204", "Invalid base class expression"); },
            ExprKind::Subscript { value, slice } =>
            {
                let Some(head) = expr_chain(value) else { check_expr(b, ctx, None); ctx.span_error(b.span, "TY204", "Invalid generic base class"); continue; };
                if matches!(head.as_str(), "Generic" | "typing.Generic") { continue; }
                if head.contains('.') { check_dotted_base(cls_name, cls_def_id, &head, b.span, ctx); } else { check_base_name(cls_name, cls_def_id, &head, value.span, is_enum, ctx); }
                if let SubscriptSlice::Index(idx) = slice.as_ref()
                {
                    let items = match &idx.kind { ExprKind::Tuple(vs) => vs.as_slice(), _ => std::slice::from_ref(idx.as_ref()) };
                    for item in items { if let Some(tn) = expr_to_type_node(item) { check_base_type_arg_defined(cls_name, &tn, &tp_set, item.span, ctx); resolve_type_node(&tn, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &tp_set, None); } }
                }
            }
            _ => { check_expr(b, ctx, None); ctx.span_error(b.span, "TY204", "Invalid base class expression"); }
        }
    }
}

fn check_base_name(cls_name: &str, cls_def_id: &str, id: &str, span: Span, is_enum: bool, ctx: &mut CheckContext)
{
    if id == cls_name { ctx.span_error(span, "TY204", format!("Class '{cls_name}' cannot inherit from itself")); return; }
    if matches!(id, "Generic" | "object") || EXCEPTION_NAMES.contains(&id) || (is_enum && matches!(id, "str" | "int" | "float" | "bytes")) { return; }
    if ctx.in_func && ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, id).is_none() && ctx.fn_local_decls.contains(id) { ctx.span_error(span, "TY202", format!("Local name '{id}' referenced before declaration")); return; }
    if let Some(sym) = ctx.scopes.lookup(ctx.scope, id)
    {
        if !is_defined_at_point(id, ctx) && matches!(sym.kind, SymbolKind::Class | SymbolKind::Interface | SymbolKind::Func | SymbolKind::Import) { ctx.span_error(span, "TY202", format!("Base class '{id}' referenced before definition")); return; }
        let bt = unwrap_base(&sym.ty, &ctx.type_env);
        if matches!(&bt, TType::Class(c) if c.def_id == cls_def_id) { ctx.span_error(span, "TY204", format!("Class '{cls_name}' cannot inherit from itself")); }
        else if !matches!(bt, TType::Class(_) | TType::Interface(_) | TType::Unknown | TType::Error) && !(matches!(sym.kind, SymbolKind::Class | SymbolKind::Import) && crate::types::_union_base::is_class_union(&bt, &ctx.type_env)) { ctx.span_error(span, "TY204", format!("Invalid base class '{id}' of type '{}'", format_type(&bt))); }
        return;
    }
    if lookup_builtin_value(id).is_some() { ctx.span_error(span, "TY204", format!("Cannot inherit from built-in '{id}'")); }
    else { ctx.span_error(span, "TY202", format!("Undeclared base class '{id}'")); }
}

fn check_dotted_base(cls_name: &str, cls_def_id: &str, chain: &str, span: Span, ctx: &mut CheckContext)
{
    let parts: Vec<&str> = chain.split('.').collect();
    let Some(root) = parts.first() else { ctx.span_error(span, "TY202", format!("Undeclared base class '{chain}'")); return; };
    let Some(sym) = ctx.scopes.lookup(ctx.scope, root) else { ctx.span_error(span, "TY202", format!("Undeclared base class '{chain}'")); return; };
    if !is_defined_at_point(*root, ctx) { ctx.span_error(span, "TY202", format!("Module '{root}' referenced before import")); return; }
    let mut cur = resolve_type(&sym.ty, &ctx.type_env);
    for part in &parts[1..]
    {
        match cur
        {
            TType::Module(m) =>
            {
                if m.private_names.contains(*part) { ctx.span_error(span, "TY211", format!("Member '{part}' is private to module '{}'", m.name)); return; }
                let Some((_, nt)) = m.types.iter().find(|(k, _)| k == part).or_else(|| m.members.iter().find(|(k, _)| k == part)) else { ctx.span_error(span, "TY204", format!("Module '{}' has no member '{part}'", m.name)); return; };
                cur = resolve_type(nt, &ctx.type_env);
            }
            TType::Type(inner) => cur = resolve_type(&inner, &ctx.type_env),
            TType::Class(c) => { let Some(f) = c.attrs.iter().find(|a| a.name == *part && a.is_class_var) else { ctx.span_error(span, "TY204", format!("Invalid base class '{chain}'")); return; }; cur = resolve_type(&f.ty, &ctx.type_env); }
            _ => { ctx.span_error(span, "TY204", format!("Invalid base class '{chain}'")); return; }
        }
    }
    let base_t = unwrap_base(&cur, &ctx.type_env);
    if matches!(&base_t, TType::Class(c) if c.def_id == cls_def_id) { ctx.span_error(span, "TY204", format!("Class '{cls_name}' cannot inherit from itself")); }
    else if !matches!(base_t, TType::Class(_) | TType::Interface(_) | TType::Unknown | TType::Error) && !crate::types::_union_base::is_class_union(&base_t, &ctx.type_env) { ctx.span_error(span, "TY204", format!("Invalid base class '{chain}'")); }
}
