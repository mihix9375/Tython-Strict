//! Branch join, loop widening, comprehension restore, and scope restriction for `NarrowFacts`.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::flow::facts::NarrowFacts;
use crate::analysis::scope::{ScopeId, ScopeTable};
use crate::types::subtyping::{is_assignable, TypeEnv};
use crate::types::typesys::make_union;

impl NarrowFacts
{
    /// Join facts from two converging control-flow branches.
    pub(crate) fn join(&self, other: &Self, scopes: &ScopeTable, scope: ScopeId, env: &TypeEnv) -> Self
    {
        let mut keys: BTreeSet<&String> = self.var_types.keys().collect();
        keys.extend(other.var_types.keys());
        let mut var_types = HashMap::new();
        for name in keys
        {
            let Some(sym) = scopes.lookup(scope, name) else { continue; };
            let ta = self.var_types.get(name).cloned().unwrap_or_else(|| sym.ty.clone());
            let tb = other.var_types.get(name).cloned().unwrap_or_else(|| sym.ty.clone());
            let joined = if ta == sym.ty && is_assignable(&tb, &sym.ty, env) { sym.ty.clone() }
                else if tb == sym.ty && is_assignable(&ta, &sym.ty, env) { sym.ty.clone() }
                else { make_union(vec![ta, tb]) };
            if joined != sym.ty { var_types.insert(name.clone(), joined); }
        }
        let mut dict_keys = HashMap::new();
        for (dname, a_keys) in &self.dict_keys
        {
            if scopes.lookup(scope, dname).is_none() { continue; }
            if let Some(b_keys) = other.dict_keys.get(dname)
            {
                let inter: BTreeSet<String> = a_keys.intersection(b_keys).cloned().collect();
                if !inter.is_empty() { dict_keys.insert(dname.clone(), inter); }
            }
        }
        let excluded_int = self.excluded_int.intersection(&other.excluded_int).cloned().collect();
        Self { var_types, dict_keys, excluded_int, watched_clean: BTreeSet::new() }
    }

    /// Join `or`-branch `then` facts (keeping only facts established in every branch).
    pub(crate) fn join_or_branches(branches: &[Self]) -> Self
    {
        let Some(first) = branches.first() else { return Self::default(); };
        let var_types = first.var_types.keys().filter(|k| branches.iter().all(|b| b.var_types.contains_key(*k)))
            .map(|k| (k.clone(), make_union(branches.iter().filter_map(|b| b.var_types.get(k).cloned()).collect()))).collect();
        let dict_keys = first.dict_keys.iter().filter_map(|(d, fk)|
        {
            let c: BTreeSet<String> = fk.iter().filter(|k| branches.iter().all(|b| b.dict_keys.get(d).is_some_and(|ks| ks.contains(*k)))).cloned().collect();
            if c.is_empty() { None } else { Some((d.clone(), c)) }
        }).collect();
        let excluded_int = first.excluded_int.iter().filter(|k| branches.iter().all(|b| b.excluded_int.contains(*k))).cloned().collect();
        Self { var_types, dict_keys, excluded_int, watched_clean: BTreeSet::new() }
    }

    /// Intersect `self` with `after` so runtime invalidations in sub-expressions persist.
    pub(crate) fn intersect_surviving(&mut self, after: &Self)
    {
        self.var_types.retain(|k, pv| after.var_types.get(k) == Some(pv));
        self.dict_keys.retain(|d, pks| after.dict_keys.get(d).is_some_and(|aks| { pks.retain(|k| aks.contains(k)); !pks.is_empty() }));
        self.excluded_int.retain(|k| after.excluded_int.contains(k));
    }

    /// Drop facts from `self` only where `end` invalidated or changed them relative to `start` (`#256`).
    pub(crate) fn retain_unmutated(&mut self, start: &Self, end: &Self)
    {
        self.var_types.retain(|k, _| end.var_types.get(k) == start.var_types.get(k));
        self.dict_keys.retain(|d, pks| end.dict_keys.get(d).is_some_and(|aks| { pks.retain(|k| aks.contains(k)); !pks.is_empty() }));
        self.excluded_int.retain(|k| start.excluded_int.contains(k) == end.excluded_int.contains(k));
    }

    /// Widen narrowed types, dict-key facts, and `excluded_int` across a loop iteration.
    pub(crate) fn widen_loop(&self, body_exit: &Self, written: &HashSet<String>, scopes: &ScopeTable, scope: ScopeId) -> (Self, bool)
    {
        let mut out = self.clone();
        let mut changed = false;
        for (k, v_entry) in &self.var_types
        {
            if !written.contains(k) { continue; }
            let sym_ty = scopes.lookup(scope, k).map(|s| s.ty.clone());
            let v_exit = body_exit.var_types.get(k).cloned().or_else(|| sym_ty.clone());
            if let Some(ve) = v_exit
            {
                let j = make_union(vec![v_entry.clone(), ve]);
                if sym_ty.as_ref() == Some(&j) { out.var_types.remove(k); changed = true; }
                else if j != *v_entry { out.var_types.insert(k.clone(), j); changed = true; }
            }
            else { out.var_types.remove(k); changed = true; }
        }
        for (d, keys) in &self.dict_keys
        {
            let next: BTreeSet<String> = body_exit.dict_keys.get(d).map(|bk| keys.intersection(bk).cloned().collect()).unwrap_or_default();
            if next.len() != keys.len() { changed = true; }
            if next.is_empty() { out.dict_keys.remove(d); } else { out.dict_keys.insert(d.clone(), next); }
        }
        let ex_next: BTreeSet<String> = self.excluded_int.intersection(&body_exit.excluded_int).cloned().collect();
        if ex_next.len() != self.excluded_int.len() { changed = true; }
        out.excluded_int = ex_next;
        (out, changed)
    }

    /// Restore outer facts after a comprehension, dropping invalidated facts including `excluded_int`.
    pub(crate) fn restore_after_comp(&self, after: &Self, comp_targets: &HashSet<String>) -> Self
    {
        let mut out = self.clone();
        out.dict_keys.retain(|d, pks| after.dict_keys.get(d).is_some_and(|aks| { pks.retain(|k| aks.contains(k)); !pks.is_empty() }));
        out.var_types.retain(|k, t|
        {
            if comp_targets.contains(k) { return true; }
            let Some(at) = after.var_types.get(k) else { return false; };
            if at != t { *t = make_union(vec![t.clone(), at.clone()]); }
            true
        });
        out.excluded_int.retain(|k| comp_targets.contains(k) || after.excluded_int.contains(k));
        out
    }

    /// Drop facts belonging to branch-local variables or variables that locally shadowed outer ones.
    pub(crate) fn restrict_to_scope(&mut self, branch_scope: ScopeId, outer_scope: ScopeId, scopes: &ScopeTable)
    {
        let visible = |k: &str| scopes.lookup(outer_scope, k).is_some() && scopes.lookup_local(branch_scope, k).is_none();
        self.var_types.retain(|k, _| visible(k));
        self.excluded_int.retain(|k| visible(k));
        self.dict_keys.retain(|d, ks|
        {
            if !visible(d) { return false; }
            ks.retain(|tok| tok.strip_prefix("name:").is_none_or(visible));
            !ks.is_empty()
        });
    }
}
