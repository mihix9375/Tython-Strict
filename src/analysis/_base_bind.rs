//! Type-node extraction and base-class resolution helpers for the binder.

use std::collections::BTreeSet;

use crate::analysis::_import_bind::resolve_module_type;
use crate::analysis::_pyi_types::expr_chain;
use crate::analysis::builtins::{exception_class_type, EXCEPTION_NAMES};
use crate::analysis::type_resolve::resolve_type_node;
use crate::analysis::type_subst::instantiate_generic;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{BinOp, Expr, ExprKind, SubscriptSlice, TypeNode};
use crate::types::subtyping::TypeEnv;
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
        ExprKind::Binary { op: BinOp::BitOr, left, right } =>
        {
            Some(TypeNode::Union { id, members: vec![expr_to_type_node(left)?, expr_to_type_node(right)?], span })
        }
        ExprKind::Subscript { value, slice } =>
        {
            let SubscriptSlice::Index(idx) = slice.as_ref() else { return None; };
            let args = match &idx.kind
            {
                ExprKind::Tuple(vs) => vs.iter().filter_map(expr_to_type_node).collect(),
                _ => vec![expr_to_type_node(idx)?],
            };
            Some(TypeNode::Named { id, name: expr_chain(value)?, args, span })
        }
        _ => None,
    }
}

/// Resolve base-class expressions into base names and instantiated `TType`s.
pub(super) fn resolve_class_bases(
    bases: &[Expr], env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str, tp: &BTreeSet<String>,
) -> (Vec<String>, Vec<TType>)
{
    let (mut names, mut tys) = (Vec::new(), Vec::new());
    for b in bases
    {
        match &b.kind
        {
            ExprKind::Name(id) if !matches!(id.as_str(), "Generic" | "object") =>
            {
                names.push(id.clone());
                if EXCEPTION_NAMES.contains(&id.as_str()) { tys.push(exception_class_type(id)); }
                else if let Some(t) = env.get(id) { tys.push(t.clone()); }
            }
            ExprKind::Attribute { .. } => if let Some(c) = expr_chain(b)
            {
                if !matches!(c.as_str(), "typing.Generic" | "typing.Protocol")
                {
                    names.push(c.clone());
                    if let Some(t) = resolve_module_type(&c, &[], b.span, env, diags, filename, tp) { tys.push(t); }
                }
            },
            ExprKind::Subscript { value, slice } => if let Some(head) = expr_chain(value)
            {
                if matches!(head.as_str(), "Generic" | "typing.Generic") { continue; }
                names.push(head.clone());
                let arg_ns: Vec<TypeNode> = match slice.as_ref()
                {
                    SubscriptSlice::Index(idx) => match &idx.kind
                    {
                        ExprKind::Tuple(vs) => vs.iter().filter_map(expr_to_type_node).collect(),
                        _ => expr_to_type_node(idx).into_iter().collect(),
                    },
                    SubscriptSlice::Slice { .. } => Vec::new(),
                };
                if head.contains('.')
                {
                    if let Some(t) = resolve_module_type(&head, &arg_ns, b.span, env, diags, filename, tp) { tys.push(t); }
                }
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
