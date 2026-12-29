//! Recursive alias thunk collection and rendering for `@boundary` (#4, #11).

use std::collections::{BTreeMap, BTreeSet};

use crate::codegen::_boundary_lookup::lookup_alias;
use crate::codegen::_py_repr::py_repr_str;
use crate::codegen::_spec_wrap::wrap_return_spec;
use crate::codegen::boundary::ttype_to_spec_rec;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{InterfaceType, TType};

/// Sanitize an alias name into a valid Python thunk function identifier.
pub(super) fn thunk_fn_name(alias: &str) -> String
{
    let disp = crate::types::display_type_ref(alias);
    let clean: String = disp
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if !crate::types::is_internal_type_key(alias) { return format!("_tython_spec_{clean}"); }
    let mut h: u32 = 0x811c_9dc5;
    for b in alias.bytes() { h ^= u32::from(b); h = h.wrapping_mul(0x0100_0193); }
    format!("_tython_spec_{clean}_{h:08x}")
}

/// If `name` is already in `seen`, return its thunk reference (or `"object"` if unresolvable).
pub(super) fn check_seen_thunk(
    name: &str,
    seen: &BTreeSet<String>,
    type_env: &TypeEnv,
    requested_thunks: &mut BTreeSet<String>,
) -> Option<String>
{
    if !seen.contains(name) { return None; }
    if lookup_alias(name, type_env).is_some()
    {
        requested_thunks.insert(name.to_string());
        Some(thunk_fn_name(name))
    }
    else { Some("object".to_string()) }
}

/// Format an `InterfaceType` runtime check tuple `('interface', name, {attrs}, (methods))`.
pub(super) fn format_iface_spec(
    iface: &InterfaceType,
    type_env: &TypeEnv,
    next_seen: &BTreeSet<String>,
    thunks: &mut BTreeSet<String>,
    hints: &BTreeMap<String, String>,
) -> String
{
    let attrs: Vec<String> = iface.attrs.iter().map(|f|
    {
        let bs = ttype_to_spec_rec(&f.ty, type_env, next_seen, thunks, hints);
        let spec = if f.required { bs } else { format!("('union', {bs}, None)") };
        format!("{}: {spec}", py_repr_str(&f.name))
    }).collect();
    let methods: Vec<String> = iface.methods.iter().map(|(m, _)| py_repr_str(m)).collect();
    let m_tup = if methods.len() == 1 { format!("({},)", methods[0]) }
    else { format!("({})", methods.join(", ")) };
    format!("('interface', {}, {{{}}}, {m_tup})", py_repr_str(&iface.name), attrs.join(", "))
}

/// Expand all requested recursive alias thunks and transitively referenced thunks.
pub(super) fn resolve_boundary_thunks(
    requested: &BTreeSet<String>,
    type_env: &TypeEnv,
    out: &mut BTreeMap<String, String>,
)
{
    let mut queue: Vec<String> = requested.iter().cloned().collect();
    while let Some(alias) = queue.pop()
    {
        if out.contains_key(&alias) { continue; }
        let Some(target) = lookup_alias(&alias, type_env) else { continue; };
        if matches!(target, TType::TypeRef(r) if r == &alias)
        {
            out.insert(alias, "object".into());
            continue;
        }
        let mut seen = BTreeSet::new();
        let disp = crate::types::display_type_ref(&alias);
        let is_self_named = matches!(target, TType::TypedDict(s) if s.name.as_deref() == Some(disp))
            || matches!(target, TType::Interface(i) if i.name == disp)
            || matches!(target, TType::Class(c) if c.def_id == alias || c.name == alias);
        if !is_self_named { seen.insert(alias.clone()); }
        let mut extra = BTreeSet::new();
        let body_spec = ttype_to_spec_rec(target, type_env, &seen, &mut extra, &BTreeMap::new());
        out.insert(alias, body_spec);
        for req in extra { if !out.contains_key(&req) { queue.push(req); } }
    }
}

/// Render all collected boundary thunk functions wrapped `<= 100` chars.
pub(super) fn render_boundary_thunks(thunks: &BTreeMap<String, String>) -> Vec<String>
{
    let mut blocks = Vec::new();
    for (alias, spec) in thunks
    {
        let mut lines = vec![format!("def {}() -> object:", thunk_fn_name(alias))];
        lines.extend(wrap_return_spec(spec, "    "));
        blocks.push(lines.join("\n"));
    }
    blocks
}
