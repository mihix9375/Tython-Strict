//! Full Python/TypeScript callable signature assignability checking.

use std::collections::{HashMap, HashSet};

use crate::types::subtyping::{is_assignable_inner, TypeEnv, VisitedSet};
use crate::types::typesys::{FuncType, ParamKind, ParamType, TType};

struct SigView<'a>
{
    pos: Vec<(usize, &'a ParamType)>,
    kw_only: Vec<&'a ParamType>,
    kw_by_name: HashMap<&'a str, (Option<usize>, usize, &'a ParamType)>,
    varargs: Option<&'a ParamType>,
    kwargs: Option<&'a ParamType>,
}

fn build_view(fn_t: &FuncType) -> SigView<'_>
{
    let mut pos = Vec::new();
    let mut kw_only = Vec::new();
    let mut kw_by_name = HashMap::new();
    let mut varargs = None;
    let mut kwargs = None;
    for (idx, p) in fn_t.params.iter().enumerate()
    {
        match p.kind
        {
            ParamKind::PosOnly => pos.push((idx, p)),
            ParamKind::PosOrKw =>
            {
                let pos_idx = pos.len();
                pos.push((idx, p));
                kw_by_name.insert(p.name.as_str(), (Some(pos_idx), idx, p));
            }
            ParamKind::KwOnly =>
            {
                kw_only.push(p);
                kw_by_name.insert(p.name.as_str(), (None, idx, p));
            }
            ParamKind::VarArgs => varargs = Some(p),
            ParamKind::KwArgs => kwargs = Some(p),
        }
    }
    SigView { pos, kw_only, kw_by_name, varargs, kwargs }
}

fn effective_ret(fn_t: &FuncType) -> TType
{
    if fn_t.is_async { TType::Awaitable(fn_t.ret.clone()) }
    else { (*fn_t.ret).clone() }
}

/// Check full callable assignability: covariance of return type (accounting for `is_async` ->
/// `Awaitable`), contravariance of params, positional/keyword compatibility, exact keyword
/// name matching, and default/optionality constraints.
pub fn func_assignable(src: &FuncType, dst: &FuncType, env: &TypeEnv, visited: &mut VisitedSet) -> bool
{
    if !src.overloads.is_empty() && src.overloads.iter().any(|ov| func_assignable(ov, dst, env, visited)) { return true; }
    if !is_assignable_inner(&effective_ret(src), &effective_ret(dst), env, visited) { return false; }
    if src.any_params || dst.any_params { return true; }
    if dst.param_spec.is_some()
    {
        if src.param_spec.is_some() && src.param_spec != dst.param_spec { return false; }
        let lead = dst.params.len();
        return src.params.len() >= lead
            && src.params.iter().zip(dst.params.iter()).all(|(sp, dp)| is_assignable_inner(&dp.ty, &sp.ty, env, visited));
    }
    if src.param_spec.is_some() { return false; }
    let sv = build_view(src);
    let dv = build_view(dst);
    let mut satisfied = vec![false; src.params.len()];

    if !check_positional(&sv, &dv, &mut satisfied, env, visited) { return false; }
    if !check_keywords(&sv, &dv, &mut satisfied, env, visited) { return false; }
    if !check_variadics(&sv, &dv, env, visited) { return false; }

    src.params.iter().enumerate().all(|(idx, sp)|
    {
        satisfied[idx] || sp.has_default || matches!(sp.kind, ParamKind::VarArgs | ParamKind::KwArgs)
    })
}

fn check_positional(
    sv: &SigView<'_>,
    dv: &SigView<'_>,
    satisfied: &mut [bool],
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    for (i, &(_, dp)) in dv.pos.iter().enumerate()
    {
        if let Some(&(s_idx, sp)) = sv.pos.get(i)
        {
            if !is_assignable_inner(&dp.ty, &sp.ty, env, visited) { return false; }
            if dp.has_default && !sp.has_default { return false; }
            let exact_kw = sp.kind == ParamKind::PosOrKw && sp.name == dp.name;
            if !dp.has_default && (dp.kind == ParamKind::PosOnly || exact_kw)
            {
                satisfied[s_idx] = true;
            }
        }
        else if let Some(s_var) = sv.varargs
        {
            if !is_assignable_inner(&dp.ty, &s_var.ty, env, visited) { return false; }
        }
        else { return false; }
    }
    true
}

fn check_keywords(
    sv: &SigView<'_>,
    dv: &SigView<'_>,
    satisfied: &mut [bool],
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    for (i, &(_, dp)) in dv.pos.iter().enumerate()
    {
        if dp.kind != ParamKind::PosOrKw { continue; }
        match sv.kw_by_name.get(dp.name.as_str())
        {
            Some(&(Some(j), _, _)) => { if j != i { return false; } }
            Some(&(None, _, sp)) =>
            {
                if !is_assignable_inner(&dp.ty, &sp.ty, env, visited) { return false; }
                if dp.has_default && !sp.has_default { return false; }
            }
            None =>
            {
                let Some(sk) = sv.kwargs else { return false; };
                if !is_assignable_inner(&dp.ty, &sk.ty, env, visited) { return false; }
            }
        }
    }
    for &dp in &dv.kw_only
    {
        match sv.kw_by_name.get(dp.name.as_str())
        {
            Some(&(pos_opt, s_idx, sp)) =>
            {
                if let Some(j) = pos_opt
                {
                    if j < dv.pos.len() || dv.varargs.is_some() { return false; }
                }
                if !is_assignable_inner(&dp.ty, &sp.ty, env, visited) { return false; }
                if dp.has_default && !sp.has_default { return false; }
                if !dp.has_default { satisfied[s_idx] = true; }
            }
            None =>
            {
                let Some(sk) = sv.kwargs else { return false; };
                if !is_assignable_inner(&dp.ty, &sk.ty, env, visited) { return false; }
            }
        }
    }
    true
}

fn check_variadics(
    sv: &SigView<'_>,
    dv: &SigView<'_>,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    if let Some(d_var) = dv.varargs
    {
        let Some(s_var) = sv.varargs else { return false; };
        if !is_assignable_inner(&d_var.ty, &s_var.ty, env, visited) { return false; }
        for &(_, sp) in sv.pos.iter().skip(dv.pos.len())
        {
            if !is_assignable_inner(&d_var.ty, &sp.ty, env, visited) { return false; }
        }
    }
    if let Some(d_kw) = dv.kwargs
    {
        let Some(s_kw) = sv.kwargs else { return false; };
        if !is_assignable_inner(&d_kw.ty, &s_kw.ty, env, visited) { return false; }
        let dst_kw_names: HashSet<&str> = dv.kw_by_name.keys().copied().collect();
        for (&name, &(pos_opt, _, sp)) in &sv.kw_by_name
        {
            if dst_kw_names.contains(name) { continue; }
            if let Some(j) = pos_opt
            {
                if j < dv.pos.len() || dv.varargs.is_some() { return false; }
            }
            if !is_assignable_inner(&d_kw.ty, &sp.ty, env, visited) { return false; }
        }
    }
    true
}
