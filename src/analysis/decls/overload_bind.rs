//! Helper for `@overload` signature accumulation and PEP 695/696 `TypeParamSpec` binding (`#284`, `#285`).

use std::collections::BTreeSet;

use crate::analysis::decls::sig::has_dec_name;
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, Stmt, StmtKind};
use crate::syntax::TypeParamSpec;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{make_union, FuncType, TType};

/// Return `true` if `decorators` marks an `@overload` declaration.
pub(crate) fn is_overload_dec(decorators: &[Expr]) -> bool { has_dec_name(decorators, "overload") }

/// Resolve `TypeParamSpec`s into `(tp_bounds, tp_defaults, local_env_entries)`.
pub(crate) fn resolve_tp_specs(
    specs: &[TypeParamSpec],
    env: &TypeEnv,
    diags: &mut Vec<Diagnostic>,
    filename: &str,
    extra_tp: &BTreeSet<String>,
) -> (Vec<(String, Vec<TType>, bool)>, Vec<Option<TType>>, Vec<(String, TType)>)
{
    let mut tp_set = extra_tp.clone();
    for s in specs { tp_set.insert(s.name.clone()); }
    let mut bounds_out = Vec::new();
    let mut defaults_out = Vec::with_capacity(specs.len());
    let mut local_vars = Vec::with_capacity(specs.len());
    for s in specs
    {
        if s.is_param_spec
        {
            local_vars.push((s.name.clone(), TType::TypeVar { name: format!("__ps::{}", s.name), bound: None }));
        }
        else if let Some(ref bn) = s.bound
        {
            let bt = resolve_type_node(bn, env, diags, filename, &tp_set, None);
            bounds_out.push((s.name.clone(), vec![bt.clone()], false));
            local_vars.push((s.name.clone(), TType::TypeVar { name: s.name.clone(), bound: Some(Box::new(bt)) }));
        }
        else if !s.constraints.is_empty()
        {
            let cs: Vec<TType> = s.constraints.iter().map(|c| resolve_type_node(c, env, diags, filename, &tp_set, None)).collect();
            let ub = make_union(cs.clone());
            bounds_out.push((s.name.clone(), cs, true));
            local_vars.push((s.name.clone(), TType::TypeVar { name: s.name.clone(), bound: Some(Box::new(ub)) }));
        }
        else
        {
            local_vars.push((s.name.clone(), TType::TypeVar { name: s.name.clone(), bound: None }));
        }
        let def_t = s.default.as_ref().map(|d| resolve_type_node(d, env, diags, filename, &tp_set, None));
        defaults_out.push(def_t);
    }
    (bounds_out, defaults_out, local_vars)
}

/// Bind `tp_bounds` onto `TypeVar` entries inside `params` and `ret` of a `FuncType`.
pub(crate) fn apply_bounds_to_type(ty: &TType, bounds: &[(String, Vec<TType>, bool)]) -> TType
{
    if bounds.is_empty() { return ty.clone(); }
    let mut map = std::collections::HashMap::new();
    for (tv, bs, is_c) in bounds
    {
        let ub = if *is_c { make_union(bs.clone()) } else if let Some(b) = bs.first() { b.clone() } else { continue; };
        map.insert(tv.clone(), TType::TypeVar { name: tv.clone(), bound: Some(Box::new(ub)) });
    }
    crate::types::subst::substitute_type_vars(ty, &map)
}

/// Record a function's `overloads` map entry in declaration order (`#284`).
pub(crate) fn attach_overload_or_finalize(
    pending: &mut std::collections::HashMap<String, Vec<FuncType>>,
    name: &str,
    is_overload: bool,
    mut fn_t: FuncType,
) -> Option<FuncType>
{
    if is_overload
    {
        pending.entry(name.to_string()).or_default().push(fn_t);
        None
    }
    else
    {
        if let Some(ovs) = pending.remove(name) { fn_t.overloads = ovs; }
        Some(fn_t)
    }
}

/// Report `TY204` for any `@overload` sequence in `stmts` lacking a non-`@overload` implementation.
pub(crate) fn report_missing_overload_impls(
    pending: &std::collections::HashMap<String, Vec<FuncType>>,
    stmts: &[Stmt],
    filename: &str,
    diags: &mut Vec<Diagnostic>,
)
{
    for name in pending.keys()
    {
        let Some(stmt) = stmts.iter().find(|s| matches!(&s.kind, StmtKind::FuncDef { name: mn, decorators, .. } if mn == name && is_overload_dec(decorators))) else { continue; };
        let is_abs = matches!(&stmt.kind, StmtKind::FuncDef { decorators, .. } if has_dec_name(decorators, "abstractmethod"));
        if !is_abs
        {
            diags.push(Diagnostic::error_span(filename, stmt.span, "TY204", format!("Overloaded function '{name}' lacks an implementation")));
        }
    }
}
