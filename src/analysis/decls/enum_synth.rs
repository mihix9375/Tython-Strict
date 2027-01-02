//! First-class `Enum` / `IntEnum` / `StrEnum` / `Flag` / `IntFlag` / `auto()` synthesis (`#282`).

use std::collections::BTreeSet;

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, TypeNode};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FieldSpec, FuncType, ParamType, TType};

/// Concrete stdlib `enum` base flavor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumKind
{
    Plain,
    Int,
    Str,
    Flag,
    IntFlag,
}

fn strip_enum_prefix(name: &str) -> &str
{
    name.strip_prefix("enum.").unwrap_or(name)
}

/// Return the `EnumKind` matching a bare/qualified `enum` base class name.
pub(crate) fn enum_kind_of_name(name: &str) -> Option<EnumKind>
{
    match strip_enum_prefix(name)
    {
        "Enum" => Some(EnumKind::Plain),
        "IntEnum" => Some(EnumKind::Int),
        "StrEnum" => Some(EnumKind::Str),
        "Flag" => Some(EnumKind::Flag),
        "IntFlag" => Some(EnumKind::IntFlag),
        _ => None,
    }
}

/// Detect whether `cls` derives directly or transitively from an `enum` base class.
pub(crate) fn detect_enum_kind(cls: &ClassType, env: &TypeEnv) -> Option<EnumKind>
{
    let mut seen = BTreeSet::new();
    detect_rec(cls, env, &mut seen)
}

fn detect_rec(cls: &ClassType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> Option<EnumKind>
{
    if !seen.insert(cls.def_id.clone()) { return None; }
    for bn in &cls.bases
    {
        if let Some(k) = enum_kind_of_name(bn) { return Some(k); }
        if let Some(TType::Class(bc)) = env.get(bn).map(|t| resolve_type(t, env))
        {
            if let Some(k) = detect_rec(&bc, env, seen) { return Some(k); }
        }
    }
    for bt in &cls.base_types
    {
        if let TType::Class(bc) = resolve_type(bt, env)
        {
            if let Some(k) = enum_kind_of_name(&bc.name) { return Some(k); }
            if let Some(k) = detect_rec(&bc, env, seen) { return Some(k); }
        }
    }
    None
}

fn is_classvar_ann(ann: Option<&TypeNode>) -> bool
{
    matches!(ann, Some(TypeNode::Named { name, .. }) if matches!(name.as_str(), "ClassVar" | "typing.ClassVar"))
}

fn is_auto_call(expr: &Expr) -> bool
{
    match &expr.kind
    {
        ExprKind::Call { func, .. } => match &func.kind
        {
            ExprKind::Name(n) => n == "auto",
            ExprKind::Attribute { attr, .. } => attr == "auto",
            _ => false,
        },
        _ => false,
    }
}

fn lit_key(e: &Expr) -> Option<String>
{
    match &e.kind
    {
        ExprKind::Int(n) => Some(format!("i:{n}")), ExprKind::Float(f) => Some(format!("f:{f}")),
        ExprKind::Str(s) => Some(format!("s:{s}")), ExprKind::Bytes(b) => Some(format!("b:{b}")),
        ExprKind::Bool(b) => Some(format!("i:{}", if *b { 1 } else { 0 })), ExprKind::NoneLit => Some("n".into()),
        ExprKind::Unary { op: crate::syntax::ast::UnaryOp::Neg, operand } => if let ExprKind::Int(n) = &operand.kind { Some(format!("i:-{n}")) } else { None },
        _ => None,
    }
}

fn infer_member_val_type(expr: &Expr, kind: EnumKind, env: &TypeEnv, prior: &std::collections::HashMap<String, TType>) -> TType
{
    if is_auto_call(expr) { return if kind == EnumKind::Str { TType::str() } else { TType::int() }; }
    match &expr.kind
    {
        ExprKind::Int(_) => TType::int(), ExprKind::Float(_) => TType::float(), ExprKind::Complex(_) => TType::complex(),
        ExprKind::Str(_) | ExprKind::RawPyStr(_) => TType::str(), ExprKind::Bytes(_) => TType::bytes(),
        ExprKind::Bool(_) => TType::bool(), ExprKind::NoneLit => TType::none(),
        ExprKind::Name(id) => prior.get(id).or_else(|| env.get(id)).cloned().unwrap_or(TType::Unknown),
        ExprKind::Unary { operand, .. } => infer_member_val_type(operand, kind, env, prior),
        ExprKind::Binary { op, left, right } =>
        {
            let (lt, rt) = (infer_member_val_type(left, kind, env, prior), infer_member_val_type(right, kind, env, prior));
            if matches!(op, crate::syntax::ast::BinOp::LShift | crate::syntax::ast::BinOp::RShift | crate::syntax::ast::BinOp::BitOr | crate::syntax::ast::BinOp::BitAnd | crate::syntax::ast::BinOp::BitXor)
            { if lt == rt && !matches!(lt, TType::Unknown) { lt } else { TType::int() } }
            else if lt == rt { lt } else { TType::Unknown }
        }
        ExprKind::Tuple(es) => TType::Tuple { elems: es.iter().map(|e| infer_member_val_type(e, kind, env, prior)).collect(), variadic: false },
        _ => if kind == EnumKind::Str { TType::str() } else if matches!(kind, EnumKind::Int | EnumKind::Flag | EnumKind::IntFlag) { TType::int() } else { TType::Unknown },
    }
}

/// Synthesize enum member types, `.name`, `.value`, value-lookup `__init__`, and primitive/flag traits.
pub(crate) fn synthesize_enum(
    stmt: &Stmt, cls: &mut ClassType, env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> bool
{
    let Some(kind) = detect_enum_kind(cls, env) else { return false; };
    let StmtKind::ClassDef { body, decorators, .. } = &stmt.kind else { return false; };
    let is_unique = decorators.iter().any(|d| matches!(&d.kind, ExprKind::Name(n) if n == "unique") || matches!(&d.kind, ExprKind::Attribute { attr, .. } if attr == "unique"));
    for bt in &cls.base_types
    {
        if let TType::Class(bc) = resolve_type(bt, env)
        {
            if bc.enum_members.as_ref().is_some_and(|ms| !ms.is_empty())
            { diags.push(Diagnostic::error_span(filename, stmt.span, "TY204", format!("Cannot subclass non-empty Enum '{}'", bc.name))); }
        }
    }
    let self_ref = TType::TypeRef(cls.def_id.clone());
    let (mut member_names, mut val_types, mut seen_n, mut seen_v, mut prior_v) = (Vec::new(), Vec::new(), BTreeSet::new(), BTreeSet::new(), std::collections::HashMap::new());
    for s in body
    {
        let (mn, val_e) = match &s.kind
        {
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(mn), .. }, value, op: None } if !mn.starts_with("__") && mn != "_ignore_" && mn != "_order_" => (mn, value),
            StmtKind::VarDecl { name: mn, type_ann, value: Some(val), .. } if !mn.starts_with("__") && mn != "_ignore_" && mn != "_order_" && !is_classvar_ann(type_ann.as_ref()) => (mn, val),
            _ => continue,
        };
        if !seen_n.insert(mn.clone()) { diags.push(Diagnostic::error_span(filename, s.span, "TY204", format!("Duplicate Enum member '{mn}'"))); continue; }
        if is_unique { if let Some(k) = lit_key(val_e) { if !seen_v.insert(k) { diags.push(Diagnostic::error_span(filename, s.span, "TY204", format!("Duplicate value in @unique Enum '{}'", cls.name))); } } }
        let vt = infer_member_val_type(val_e, kind, env, &prior_v);
        prior_v.insert(mn.clone(), vt.clone());
        member_names.push(mn.clone()); val_types.push(vt);
    }
    for mn in &member_names
    {
        cls.attrs.retain(|a| a.name != *mn);
        cls.attrs.push(FieldSpec { name: mn.clone(), ty: self_ref.clone(), required: true, is_private: false, has_default: true, dc_init: false, dc_kw_only: None, dc_compare: false, dc_init_only: false, is_class_var: true });
    }
    let val_t = match kind { EnumKind::Int | EnumKind::IntFlag if val_types.is_empty() => TType::int(), EnumKind::Str if val_types.is_empty() => TType::str(), _ if val_types.is_empty() => TType::Unknown, _ => make_union(val_types) };
    if !cls.attrs.iter().any(|a| a.name == "name") { cls.attrs.push(FieldSpec::with_default("name", TType::str(), true, false, true)); }
    if !cls.attrs.iter().any(|a| a.name == "value") { cls.attrs.push(FieldSpec::with_default("value", val_t.clone(), true, false, true)); }
    if !cls.methods.iter().any(|(mn, _)| mn == "__init__") { cls.methods.push(("__init__".into(), FuncType::simple(vec![ParamType::new("self", self_ref, false), ParamType::new("value", val_t, false)], TType::none()))); }
    match kind
    {
        EnumKind::Int => if !cls.base_types.contains(&TType::int()) { cls.base_types.push(TType::int()); },
        EnumKind::IntFlag => { cls.is_enum_flag = true; if !cls.base_types.contains(&TType::int()) { cls.base_types.push(TType::int()); } }
        EnumKind::Str => if !cls.base_types.contains(&TType::str()) { cls.base_types.push(TType::str()); },
        EnumKind::Flag => cls.is_enum_flag = true,
        EnumKind::Plain => {}
    }
    cls.is_frozen = true; cls.enum_members = Some(member_names); true
}
