//! Base class validation (`#7`) and inheritance soundness checks (`#13`, `#14`, `#15`, `#33`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_decl_bind::expr_to_type_node;
use crate::analysis::_pyi_types::expr_chain;
use crate::analysis::builtins::{lookup_builtin_value, EXCEPTION_NAMES};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::scope::SymbolKind;
use crate::analysis::type_resolve::resolve_type_node;
use crate::analysis::type_subst::{collect_base_bundle, collect_concrete_bundle};
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::struct_sub::{func_assignable, strip_self_for};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv, VisitedSet};
use crate::types::typesys::{ClassType, FieldSpec, TType};

fn unwrap_base(ty: &TType, env: &TypeEnv) -> TType
{
    match resolve_type(ty, env) { TType::Type(inner) => resolve_type(&inner, env), other => other }
}

/// Validate every base expression of a `ClassDef` (`#7`).
pub(crate) fn check_class_bases(cls_name: &str, bases: &[Expr], tp: &[String], ctx: &mut CheckContext)
{
    let tp_set: BTreeSet<String> = tp.iter().cloned().collect();
    for b in bases
    {
        match &b.kind
        {
            ExprKind::Name(id) => check_base_name(cls_name, id, b.span, ctx),
            ExprKind::Attribute { .. } => if let Some(chain) = expr_chain(b)
            {
                if !matches!(chain.as_str(), "typing.Generic" | "typing.Protocol") { check_dotted_base(cls_name, &chain, b.span, ctx); }
            }
            else { check_expr(b, ctx, None); ctx.span_error(b.span, "TY204", "Invalid base class expression"); },
            ExprKind::Subscript { value, slice } =>
            {
                let Some(head) = expr_chain(value) else { check_expr(b, ctx, None); ctx.span_error(b.span, "TY204", "Invalid generic base class"); continue; };
                if matches!(head.as_str(), "Generic" | "typing.Generic") { continue; }
                if head.contains('.') { check_dotted_base(cls_name, &head, b.span, ctx); } else { check_base_name(cls_name, &head, value.span, ctx); }
                if let SubscriptSlice::Index(idx) = slice.as_ref()
                {
                    let items = match &idx.kind { ExprKind::Tuple(vs) => vs.as_slice(), _ => std::slice::from_ref(idx.as_ref()) };
                    for item in items { if let Some(tn) = expr_to_type_node(item) { resolve_type_node(&tn, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &tp_set, None); } }
                }
            }
            _ => { check_expr(b, ctx, None); ctx.span_error(b.span, "TY204", "Invalid base class expression"); }
        }
    }
}

fn check_base_name(cls_name: &str, id: &str, span: Span, ctx: &mut CheckContext)
{
    if id == cls_name { ctx.span_error(span, "TY204", format!("Class '{cls_name}' cannot inherit from itself")); return; }
    if matches!(id, "Generic" | "object") || EXCEPTION_NAMES.contains(&id) { return; }
    if let Some(sym) = ctx.scopes.lookup(ctx.scope, id)
    {
        if !ctx.runtime_defined.contains(id) && matches!(sym.kind, SymbolKind::Class | SymbolKind::Interface | SymbolKind::Func | SymbolKind::Import)
        {
            ctx.span_error(span, "TY202", format!("Base class '{id}' referenced before definition"));
            return;
        }
        let bt = unwrap_base(&sym.ty, &ctx.type_env);
        if !matches!(bt, TType::Class(_) | TType::Interface(_) | TType::Unknown)
        {
            ctx.span_error(span, "TY204", format!("Invalid base class '{id}' of type '{}'", format_type(&bt)));
        }
        return;
    }
    if lookup_builtin_value(id).is_some() { ctx.span_error(span, "TY204", format!("Cannot inherit from built-in '{id}'")); }
    else { ctx.span_error(span, "TY202", format!("Undeclared base class '{id}'")); }
}

fn check_dotted_base(cls_name: &str, chain: &str, span: Span, ctx: &mut CheckContext)
{
    let parts: Vec<&str> = chain.split('.').collect();
    let Some(root) = parts.first() else { ctx.span_error(span, "TY202", format!("Undeclared base class '{chain}'")); return; };
    let Some(sym) = ctx.scopes.lookup(ctx.scope, root) else { ctx.span_error(span, "TY202", format!("Undeclared base class '{chain}'")); return; };
    if !ctx.runtime_defined.contains(*root) { ctx.span_error(span, "TY202", format!("Module '{root}' referenced before import")); return; }
    let mut cur = resolve_type(&sym.ty, &ctx.type_env);
    for part in &parts[1..]
    {
        let TType::Module(m) = cur else { ctx.span_error(span, "TY204", format!("Invalid base class '{chain}'")); return; };
        if m.private_names.contains(*part) { ctx.span_error(span, "TY211", format!("Member '{part}' is private to module '{}'", m.name)); return; }
        let Some((_, nt)) = m.types.iter().find(|(k, _)| k == part).or_else(|| m.members.iter().find(|(k, _)| k == part)) else
        {
            ctx.span_error(span, "TY204", format!("Module '{}' has no member '{part}'", m.name)); return;
        };
        cur = resolve_type(nt, &ctx.type_env);
    }
    let base_t = unwrap_base(&cur, &ctx.type_env);
    if matches!(&base_t, TType::Class(c) if c.name == cls_name) { ctx.span_error(span, "TY204", format!("Class '{cls_name}' cannot inherit from itself")); }
    else if !matches!(base_t, TType::Class(_) | TType::Interface(_) | TType::Unknown) { ctx.span_error(span, "TY204", format!("Invalid base class '{chain}'")); }
}

fn has_cycle(target: &str, ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    let TType::Class(c) = resolve_type(ty, env) else { return false; };
    if c.name == target { return true; }
    if !seen.insert(c.name.clone()) { return false; }
    if !c.base_types.is_empty() { return c.base_types.iter().any(|bt| has_cycle(target, bt, env, seen)); }
    c.bases.iter().any(|bn| has_cycle(target, &TType::TypeRef(bn.clone()), env, seen))
}

/// Enforce inheritance soundness (`#13` overrides, `#14` field invariance, `#15` privacy, `#33` interfaces).
pub(crate) fn check_inheritance(stmt: &Stmt, cls: &ClassType, ctx: &mut CheckContext)
{
    let StmtKind::ClassDef { methods, fields, .. } = &stmt.kind else { return; };
    let mut seen = BTreeSet::new();
    let cyclic = if !cls.base_types.is_empty() { cls.base_types.iter().any(|bt| has_cycle(&cls.name, bt, &ctx.type_env, &mut seen)) }
    else { cls.bases.iter().any(|bn| has_cycle(&cls.name, &TType::TypeRef(bn.clone()), &ctx.type_env, &mut seen)) };
    if cyclic { ctx.span_error(stmt.span, "TY204", format!("Circular inheritance involving class '{}'", cls.name)); return; }

    let m_spans: HashMap<&str, Span> = methods.iter().filter_map(|m| match &m.kind { StmtKind::FuncDef { name, .. } => Some((name.as_str(), m.span)), _ => None }).collect();
    let f_spans: HashMap<&str, Span> = fields.iter().map(|f| (f.name.as_str(), f.span)).collect();
    let base_b = collect_base_bundle(cls, &ctx.type_env);
    let mut vis = VisitedSet::new();

    for (mn, c_fn) in &cls.methods
    {
        let sp = m_spans.get(mn.as_str()).copied().unwrap_or(stmt.span);
        if mn != "__init__" && (base_b.attrs.contains_key(mn) || base_b.properties.contains_key(mn))
        {
            ctx.span_error(sp, "TY204", format!("Method '{mn}' in '{}' cannot override base field or property", cls.name));
        }
        if mn != "__init__" { if let Some(p_fn) = base_b.methods.get(mn)
        {
            let (cs, cc, ps, pc) = (cls.static_methods.contains(mn), cls.class_methods.contains(mn), base_b.static_methods.contains(mn), base_b.class_methods.contains(mn));
            if cs != ps || cc != pc { ctx.span_error(sp, "TY204", format!("Method '{mn}' in '{}' changes static/classmethod kind", cls.name)); }
            else if !func_assignable(&strip_self_for(c_fn, cs), &strip_self_for(p_fn, ps), &ctx.type_env, &mut vis)
            {
                ctx.span_error(sp, "TY204", format!("Method '{mn}' in '{}' incompatible with base signature", cls.name));
            }
        } }
        if base_b.methods.contains_key(mn) && !base_b.private_methods.contains(mn) && cls.private_methods.contains(mn)
        {
            ctx.span_error(sp, "TY211", format!("Cannot override public method '{mn}' as private in '{}'", cls.name));
        }
    }
    for cf in &cls.attrs
    {
        let sp = f_spans.get(cf.name.as_str()).copied().unwrap_or(stmt.span);
        if let Some(pf) = base_b.attrs.get(&cf.name)
        {
            if !pf.is_private && cf.is_private { ctx.span_error(sp, "TY211", format!("Cannot redeclare public field '{}' as private", cf.name)); }
            if !is_assignable(&cf.ty, &pf.ty, &ctx.type_env) || !is_assignable(&pf.ty, &cf.ty, &ctx.type_env) || (pf.required && !cf.required)
            {
                ctx.span_error(sp, "TY204", format!("Field '{}' in '{}' incompatible with base field '{}'", cf.name, cls.name, format_type(&pf.ty)));
            }
        }
    }
    for cp in &cls.properties
    {
        let sp = m_spans.get(cp.name.as_str()).copied().unwrap_or(stmt.span);
        if let Some(pp) = base_b.properties.get(&cp.name)
        {
            if !pp.is_private && cp.is_private { ctx.span_error(sp, "TY211", format!("Cannot override public property '{}' as private", cp.name)); }
            if !is_assignable(&cp.ty, &pp.ty, &ctx.type_env) || (pp.has_setter && !cp.has_setter)
            {
                ctx.span_error(sp, "TY204", format!("Property '{}' in '{}' incompatible with base property", cp.name, cls.name));
            }
        }
    }
    check_interface_bases(stmt.span, cls, ctx);
}

fn check_interface_bases(span: Span, cls: &ClassType, ctx: &mut CheckContext)
{
    let b = collect_concrete_bundle(&TType::Class(cls.clone()), &ctx.type_env);
    let mut vis = VisitedSet::new();
    let base_ts: Vec<TType> = if !cls.base_types.is_empty() { cls.base_types.clone() }
    else { cls.bases.iter().map(|n| resolve_type(&TType::TypeRef(n.clone()), &ctx.type_env)).collect() };
    for bt in base_ts
    {
        let TType::Interface(iface) = resolve_type(&bt, &ctx.type_env) else { continue; };
        for ia in &iface.attrs
        {
            let found = b.attrs.get(&ia.name).filter(|a| !a.is_private).cloned()
                .or_else(|| b.properties.get(&ia.name).filter(|p| !p.is_private).map(|p| FieldSpec::new(&p.name, p.ty.clone(), true, false)));
            let Some(cf) = found else { ctx.span_error(span, "TY204", format!("Class '{}' must implement interface '{}' field '{}'", cls.name, iface.name, ia.name)); continue; };
            if !is_assignable(&cf.ty, &ia.ty, &ctx.type_env) || !is_assignable(&ia.ty, &cf.ty, &ctx.type_env) || (ia.required && !cf.required)
            {
                ctx.span_error(span, "TY204", format!("Field '{}' in '{}' does not match interface '{}'", ia.name, cls.name, iface.name));
            }
        }
        for (im_n, im_fn) in &iface.methods
        {
            let Some(cm_fn) = b.methods.get(im_n).filter(|_| !b.private_methods.contains(im_n)) else { ctx.span_error(span, "TY204", format!("Class '{}' must implement interface '{}' method '{im_n}'", cls.name, iface.name)); continue; };
            if !func_assignable(&strip_self_for(cm_fn, b.static_methods.contains(im_n)), &strip_self_for(im_fn, false), &ctx.type_env, &mut vis)
            {
                ctx.span_error(span, "TY204", format!("Method '{im_n}' in '{}' incompatible with interface '{}'", cls.name, iface.name));
            }
        }
    }
}
