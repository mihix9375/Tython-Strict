//! Helpers for `TypedDict` calls, legacy `TypeVar`/`ParamSpec` auto-collection, and Enum/NT hooks (`#282`, `#286`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::decls::enum_synth::synthesize_enum;
use crate::analysis::decls::namedtuple::{is_namedtuple_base, synthesize_namedtuple, try_parse_legacy_tv, try_parse_newtype};
use crate::analysis::expr::check::check_expr;
use crate::analysis::scope::{ScopeId, ScopeTable, Symbol, SymbolKind};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, Pattern, PatternKind, Stmt};
use crate::syntax::token::Span;
use crate::types::format::format_type_pair;
use crate::types::subst::collect_type_vars;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FuncType, TType, TypedDictShape};

/// Apply `Enum` or `NamedTuple` synthesis after `resolve_class_full`.
pub(crate) fn finalize_special_class(
    stmt: &Stmt, bases: &[Expr], cls: &mut ClassType, env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
)
{
    if !synthesize_enum(stmt, cls, env, diags, filename) && is_namedtuple_base(bases)
    {
        synthesize_namedtuple(cls, diags, filename, stmt.span);
    }
}

/// Bind top-level or local `NewType(...)`, `TypeVar(...)`, or `ParamSpec(...)` assignments (`#286`).
pub(crate) fn try_bind_special_assign(
    target_name: &str, value: &Expr, span: Span, scopes: &mut ScopeTable, scope: ScopeId,
    type_env: &mut TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> bool
{
    if let Some(nt) = try_parse_newtype(target_name, value, span, type_env, diags, filename)
    {
        let did = nt.def_id.clone();
        let ct = TType::Class(nt);
        type_env.insert(did, ct.clone());
        type_env.insert(target_name.to_string(), ct.clone());
        scopes.redefine(scope, Symbol::new(target_name, TType::Type(Box::new(ct)), SymbolKind::Class, span.line, span.col, false));
        return true;
    }
    if let Some(ltv) = try_parse_legacy_tv(target_name, value, type_env, diags, filename)
    {
        let tv_t = if ltv.is_param_spec
        {
            TType::TypeVar { name: format!("__ps::{}", ltv.name), bound: None }
        }
        else
        {
            let b = if !ltv.constraints.is_empty() { Some(Box::new(make_union(ltv.constraints))) }
            else { ltv.bound.map(Box::new) };
            TType::TypeVar { name: ltv.name.clone(), bound: b }
        };
        type_env.insert(target_name.to_string(), tv_t.clone());
        scopes.redefine(scope, Symbol::new(target_name, tv_t, SymbolKind::TypeAlias, span.line, span.col, false));
        return true;
    }
    false
}

/// Auto-collect free legacy `TypeVar`s referenced in `fn_t` params/ret into `fn_t.type_params`/`tp_bounds`.
pub(crate) fn collect_legacy_tvs_for_fn(fn_t: &mut FuncType, env: &TypeEnv, skip: &BTreeSet<String>)
{
    let mut found = Vec::new();
    for p in &fn_t.params { collect_type_vars(&p.ty, &mut found); }
    collect_type_vars(&fn_t.ret, &mut found);
    for tv in found
    {
        if tv.starts_with("__ps::") || tv.ends_with(".args") || tv.ends_with(".kwargs") { continue; }
        if skip.contains(&tv) || fn_t.type_params.contains(&tv) { continue; }
        if let Some(TType::TypeVar { bound, .. }) = env.get(&tv)
        {
            fn_t.type_params.push(tv.clone());
            if let Some(b) = bound
            {
                let (bs, is_c) = match b.as_ref() { TType::Union(ms) if ms.len() >= 2 => (ms.clone(), true), o => (vec![o.clone()], false) };
                if !fn_t.tp_bounds.iter().any(|(n, _, _)| n == &tv) { fn_t.tp_bounds.push((tv, bs, is_c)); }
            }
        }
    }
}

/// Type-check `Item(id=1, ...)` or `Item({"id": 1})` constructor calls for `TypedDict` classes (`#286`).
pub(crate) fn check_typeddict_ctor(
    shape: &TypedDictShape, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    if args.len() == 1 && keywords.is_empty()
    {
        let vt = check_expr(&args[0], ctx, Some(&TType::TypedDict(shape.clone())));
        if !is_assignable(&vt, &TType::TypedDict(shape.clone()), &ctx.type_env)
        {
            let (sa, sb) = format_type_pair(&vt, &TType::TypedDict(shape.clone()), &ctx.type_env, &ctx.filename);
            ctx.expr_error(&args[0], "TY204", format!("Argument type '{sa}' incompatible with '{sb}'"));
        }
        return TType::TypedDict(shape.clone());
    }
    if !args.is_empty() { for a in args { check_expr(a, ctx, None); } ctx.expr_error(call, "TY204", "TypedDict constructor takes keyword arguments or a dict"); }
    let mut seen = BTreeSet::new();
    for (kw, val) in keywords
    {
        let Some(k) = kw.as_deref() else { check_expr(val, ctx, None); continue; };
        seen.insert(k);
        if let Some(f) = shape.fields.iter().find(|f| f.name == k)
        {
            let vt = check_expr(val, ctx, Some(&f.ty));
            if !is_assignable(&vt, &f.ty, &ctx.type_env)
            {
                let (sa, sb) = format_type_pair(&vt, &f.ty, &ctx.type_env, &ctx.filename);
                ctx.expr_error(val, "TY204", format!("Field '{k}' expects '{sb}', got '{sa}'"));
            }
        }
        else { check_expr(val, ctx, None); ctx.expr_error(val, "TY204", format!("Unknown TypedDict field '{k}'")); }
    }
    for f in &shape.fields
    {
        if f.required && !seen.contains(f.name.as_str()) { ctx.expr_error(call, "TY204", format!("Missing required TypedDict field '{}'", f.name)); }
    }
    TType::TypedDict(shape.clone())
}

/// Record unguarded `Enum.MEMBER` match arms and strip fully-covered Enum classes from `remaining`.
pub(crate) fn record_enum_coverage(
    pat: &Pattern, ctx: &CheckContext, cov: &mut HashMap<String, BTreeSet<String>>, remaining: TType,
) -> TType
{
    collect_enum_pat(pat, ctx, cov);
    let ms = crate::analysis::pattern_match::types::union_members(&remaining, &ctx.type_env);
    let kept: Vec<TType> = ms.into_iter().filter(|m|
    {
        if let TType::Class(c) = m
        {
            if let Some(ref all) = c.enum_members
            {
                if !c.is_enum_flag && !all.is_empty() && cov.get(&c.def_id).is_some_and(|s| all.iter().all(|mem| s.contains(mem)))
                {
                    return false;
                }
            }
        }
        true
    }).collect();
    make_union(kept)
}

fn resolve_chain_type(chain: &str, ctx: &CheckContext) -> Option<TType>
{
    let parts: Vec<&str> = chain.split('.').collect();
    let mut cur = ctx.lookup_var(parts[0]).or_else(|| ctx.type_env.get(parts[0]).cloned())?;
    for part in &parts[1..]
    {
        cur = match resolve_type(&cur, &ctx.type_env)
        {
            TType::Module(m) => m.types.iter().chain(m.members.iter()).find(|(k, _)| k == part)?.1.clone(),
            TType::Type(i) => match resolve_type(&i, &ctx.type_env) { TType::Class(c) => c.attrs.iter().find(|a| a.name == *part && a.is_class_var)?.ty.clone(), _ => return None },
            TType::Class(c) => c.attrs.iter().find(|a| a.name == *part && a.is_class_var)?.ty.clone(),
            _ => return None,
        };
    }
    Some(cur)
}

fn collect_enum_pat(pat: &Pattern, ctx: &CheckContext, cov: &mut HashMap<String, BTreeSet<String>>)
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern: Some(p), .. } => collect_enum_pat(p, ctx, cov),
        PatternKind::MatchOr(ps) => for p in ps { collect_enum_pat(p, ctx, cov); },
        PatternKind::MatchValue(val_e) =>
        {
            if let ExprKind::Attribute { value, attr } = &val_e.kind
            {
                if let Some(chain) = crate::analysis::modules::pyi::types::expr_chain(value)
                {
                    let inner = match resolve_chain_type(&chain, ctx).map(|t| resolve_type(&t, &ctx.type_env)) { Some(TType::Type(i)) => resolve_type(&i, &ctx.type_env), Some(o) => o, None => return };
                    if let TType::Class(c) = inner
                    {
                        if c.enum_members.as_ref().is_some_and(|ms| ms.contains(attr)) { cov.entry(c.def_id).or_default().insert(attr.clone()); }
                    }
                }
            }
        }
        _ => {}
    }
}
