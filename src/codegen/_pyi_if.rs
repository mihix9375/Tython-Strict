//! Emit `.pyi` stubs for public variables and classes defined in both `if`/`else` branches (`#271`).

use std::collections::BTreeSet;

use crate::analysis::checker::CheckResult;
use crate::analysis::scope::SymbolKind;
use crate::codegen::type_emit::TypeEmitContext;
use crate::syntax::ast::{Stmt, StmtKind};
use crate::types::{display_type_ref, resolve_type, ClassType, FuncType, ParamKind, TType};
use crate::types::typesys::make_union;

/// Emit stub sections for declarations guaranteed across both branches of an `if`/`else`.
pub(super) fn emit_stub_if(stmt: &Stmt, result: &CheckResult, ctx: &mut TypeEmitContext<'_>, indent: &str) -> Vec<Vec<String>>
{
    let StmtKind::If { body, orelse, .. } = &stmt.kind else { return Vec::new(); };
    if orelse.is_empty() { return Vec::new(); }
    let (b_vars, b_cls) = collect_branch_decls(body, &result.private_names);
    let (e_vars, e_cls) = collect_branch_decls(orelse, &result.private_names);
    let mut sections: Vec<Vec<String>> = Vec::new();
    for vname in b_vars
    {
        if !e_vars.contains(&vname) || result.private_names.contains(&vname) { continue; }
        let Some(sym) = result.symbols.get(&vname) else { continue; };
        let ty_s = ctx.emit_ttype(&sym.ty).unwrap_or_else(|| "object".into());
        let ann = if sym.kind == SymbolKind::Const { ctx.needed_typing.insert("Final".into()); format!("{}[{ty_s}]", ctx.typing_sym("Final")) } else { ty_s };
        sections.push(vec![format!("{indent}{vname}: {ann}")]);
    }
    for cname in b_cls
    {
        if !e_cls.contains(&cname) || result.private_names.contains(&cname) { continue; }
        let sec = emit_merged_class(&cname, result, ctx, indent);
        if !sec.is_empty() { sections.push(sec); }
    }
    sections
}

fn push_unique(out: &mut Vec<String>, name: &str) { if !out.iter().any(|n| n == name) { out.push(name.to_string()); } }

fn collect_branch_decls(stmts: &[Stmt], priv_names: &BTreeSet<String>) -> (Vec<String>, Vec<String>)
{
    let mut vars: Vec<String> = Vec::new();
    let mut classes: Vec<String> = Vec::new();
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::VarDecl { name, is_private, .. } if !*is_private && !priv_names.contains(name) => push_unique(&mut vars, name),
            StmtKind::VarUnpack { target, is_private: false, .. } => { let mut ns = std::collections::HashSet::new(); crate::analysis::ast_walk::collect_target_names(target, &mut ns); for n in ns { if !priv_names.contains(&n) { push_unique(&mut vars, &n); } } }
            StmtKind::ClassDef { name, is_private, .. } if !*is_private && !priv_names.contains(name) => push_unique(&mut classes, name),
            StmtKind::If { body, orelse, .. } if !orelse.is_empty() =>
            {
                let (bv, bc) = collect_branch_decls(body, priv_names);
                let (ev, ec) = collect_branch_decls(orelse, priv_names);
                for v in bv { if ev.contains(&v) { push_unique(&mut vars, &v); } }
                for c in bc { if ec.contains(&c) { push_unique(&mut classes, &c); } }
            }
            _ => {}
        }
    }
    (vars, classes)
}

fn extract_class_branches(ty: &TType, result: &CheckResult) -> Vec<ClassType>
{
    match resolve_type(ty, &result.type_env)
    {
        TType::Class(c) => vec![c],
        TType::Union(ms) =>
        {
            let mut out = Vec::with_capacity(ms.len());
            for m in ms
            {
                let TType::Class(c) = resolve_type(&m, &result.type_env) else { return Vec::new(); };
                out.push(c);
            }
            out
        }
        _ => Vec::new(),
    }
}

fn emit_merged_class(name: &str, result: &CheckResult, ctx: &mut TypeEmitContext<'_>, indent: &str) -> Vec<String>
{
    let Some(ty) = result.type_env.get(name) else { return Vec::new(); };
    let branches = extract_class_branches(ty, result);
    let Some((first, rest)) = branches.split_first() else { return Vec::new(); };
    let bs = if !first.bases.is_empty() && rest.iter().all(|b| b.bases == first.bases)
    { format!("({})", first.bases.iter().map(|b| display_type_ref(b)).collect::<Vec<_>>().join(", ")) } else { String::new() };
    let mut lines = Vec::new();
    if branches.iter().all(|b| b.is_dataclass) { ctx.needed_dataclasses = true; lines.push(format!("{indent}@{}", ctx.dataclass_sym())); }
    lines.push(format!("{indent}class {name}{bs}:"));
    let body_indent = format!("{indent}    ");
    let mut inner: Vec<String> = Vec::new();
    for attr in &first.attrs
    {
        if attr.is_private { continue; }
        let mut tys = vec![attr.ty.clone()];
        let mut all_req = attr.required;
        let mut ok = true;
        for b in rest
        {
            let Some(other) = b.attrs.iter().find(|a| a.name == attr.name && !a.is_private)
            else { ok = false; break; };
            tys.push(other.ty.clone());
            all_req = all_req && other.required;
        }
        if !ok { continue; }
        if !all_req { tys.push(TType::none()); }
        let ty_s = ctx.emit_ttype(&make_union(tys)).unwrap_or_else(|| "object".into());
        inner.push(format!("{body_indent}{}: {ty_s}", attr.name));
    }
    for prop in &first.properties
    {
        if prop.is_private { continue; }
        let mut tys = vec![prop.ty.clone()];
        let mut ok = true;
        for b in rest
        {
            let Some(other) = b.properties.iter().find(|p| p.name == prop.name && !p.is_private)
            else { ok = false; break; };
            tys.push(other.ty.clone());
        }
        if !ok { continue; }
        let ty_s = ctx.emit_ttype(&make_union(tys)).unwrap_or_else(|| "object".into());
        inner.push(format!("{body_indent}@property"));
        inner.push(format!("{body_indent}def {}(self) -> {ty_s}: ...", prop.name));
    }
    for (mname, m0) in &first.methods
    {
        if first.private_methods.contains(mname) { continue; }
        let (is_static, is_cls) = (first.static_methods.contains(mname), first.class_methods.contains(mname));
        let mut ms: Vec<&FuncType> = vec![m0];
        let mut ok = true;
        for b in rest
        {
            if b.private_methods.contains(mname)
                || b.static_methods.contains(mname) != is_static
                || b.class_methods.contains(mname) != is_cls
            { ok = false; break; }
            let Some((_, mb)) = b.methods.iter().find(|(n, f)| n == mname && f.params.len() == m0.params.len())
            else { ok = false; break; };
            ms.push(mb);
        }
        if !ok { continue; }
        if is_static { inner.push(format!("{body_indent}@staticmethod")); }
        if is_cls { inner.push(format!("{body_indent}@classmethod")); }
        let p_str = format_merged_params(&ms, ctx, is_static);
        let ret_ty = make_union(ms.iter().map(|m| (*m.ret).clone()).collect());
        let ret_s = ctx.emit_ttype(&ret_ty).unwrap_or_else(|| "object".into());
        let prefix = if ms.iter().any(|m| m.is_async) { "async def " } else { "def " };
        inner.push(format!("{body_indent}{prefix}{mname}({p_str}) -> {ret_s}: ..."));
    }
    if inner.is_empty() { lines[0].push_str(" ..."); } else { lines.extend(inner); }
    lines
}

fn format_merged_params(ms: &[&FuncType], ctx: &mut TypeEmitContext<'_>, is_static: bool) -> String
{
    let m0 = ms[0];
    let last_pos_only = m0.params.iter().rposition(|p| p.kind == ParamKind::PosOnly);
    let mut parts: Vec<String> = Vec::new();
    let mut seen_star = false;
    for (idx, p0) in m0.params.iter().enumerate()
    {
        if p0.kind == ParamKind::KwOnly && !seen_star { parts.push("*".into()); seen_star = true; }
        if p0.kind == ParamKind::VarArgs { seen_star = true; }
        let mut item = match p0.kind
        {
            ParamKind::VarArgs => format!("*{}", p0.name),
            ParamKind::KwArgs => format!("**{}", p0.name),
            _ => p0.name.clone(),
        };
        if !(idx == 0 && !is_static)
        {
            let same_ty = ms.iter().all(|m| m.params[idx].ty == p0.ty);
            let ty_s = if same_ty { ctx.emit_ttype(&p0.ty).unwrap_or_else(|| "object".into()) } else { "object".into() };
            item = format!("{item}: {ty_s}");
        }
        if ms.iter().all(|m| m.params[idx].has_default) { item = format!("{item} = ..."); }
        parts.push(item);
        if last_pos_only == Some(idx) { parts.push("/".into()); }
    }
    parts.join(", ")
}
