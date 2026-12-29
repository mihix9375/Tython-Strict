//! Encapsulated `NarrowFacts` maintaining invariants across `var_types`, `dict_keys`, and `excluded_int`.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::effects::WriteValKind;
use crate::types::subtyping::{is_assignable, TypeEnv};
use crate::types::typesys::{Primitive, TType};

/// Type overrides, guaranteed dict-key membership, and `not isinstance(x, int)` exclusions.
/// Fields are `pub(super)` so only `analysis::flow` can mutate them, upholding cross-field invariants.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NarrowFacts
{
    pub(super) var_types: HashMap<String, TType>,
    pub(super) dict_keys: HashMap<String, BTreeSet<String>>,
    pub(super) excluded_int: BTreeSet<String>,
    pub(super) watched_clean: BTreeSet<String>,
}

/// Return an empty `NarrowFacts` instance.
pub fn empty_facts() -> NarrowFacts { NarrowFacts::default() }

/// Merge `extra` narrowing facts on top of `base` facts.
pub fn combine_facts(base: &NarrowFacts, extra: &NarrowFacts) -> NarrowFacts { base.combine(extra) }

/// Invalidate narrowed type and key facts mentioning variable `name`.
pub fn drop_var_facts(facts: &NarrowFacts, name: &str) -> NarrowFacts
{
    let mut out = facts.clone();
    out.invalidate_var(name);
    out
}

impl NarrowFacts
{
    /// Return `true` when no variable, dict-key, or `excluded_int` facts are recorded.
    pub fn is_empty(&self) -> bool
    {
        self.var_types.is_empty() && self.dict_keys.is_empty() && self.excluded_int.is_empty()
    }

    pub fn var_type(&self, name: &str) -> Option<&TType> { self.var_types.get(name) }
    pub fn set_var_type(&mut self, name: impl Into<String>, ty: TType) { self.var_types.insert(name.into(), ty); }
    pub fn remove_var_type(&mut self, name: &str) { self.var_types.remove(name); }
    pub fn var_types_iter(&self) -> impl Iterator<Item = (&String, &TType)> { self.var_types.iter() }

    pub fn is_excluded_int(&self, name: &str) -> bool { self.excluded_int.contains(name) }
    pub fn add_excluded_int(&mut self, name: impl Into<String>) { self.excluded_int.insert(name.into()); }
    pub fn remove_excluded_int(&mut self, name: &str) { self.excluded_int.remove(name); }
    pub fn clear_excluded_int(&mut self) { self.excluded_int.clear(); }
    pub fn mark_clean(&mut self, name: impl Into<String>) { self.watched_clean.insert(name.into()); }
    pub fn take_clean(&mut self, name: &str) -> bool { self.watched_clean.remove(name) }

    pub fn has_dict_key(&self, dict: &str, key: &str) -> bool
    {
        self.dict_keys.get(dict).is_some_and(|ks| ks.contains(key))
    }
    pub fn has_dict(&self, dict: &str) -> bool { self.dict_keys.contains_key(dict) }
    pub fn dict_names(&self) -> Vec<String> { self.dict_keys.keys().cloned().collect() }
    pub fn record_dict_key(&mut self, dict: impl Into<String>, key: impl Into<String>)
    {
        self.dict_keys.entry(dict.into()).or_default().insert(key.into());
    }
    pub fn extend_dict_keys(&mut self, dict: impl Into<String>, keys: impl IntoIterator<Item = String>)
    {
        self.dict_keys.entry(dict.into()).or_default().extend(keys);
    }
    pub fn remove_dict(&mut self, dict: &str) { self.dict_keys.remove(dict); }
    pub fn remove_dict_key(&mut self, dict: &str, key: &str)
    {
        if let Some(ks) = self.dict_keys.get_mut(dict) { ks.remove(key); if ks.is_empty() { self.dict_keys.remove(dict); } }
    }
    pub fn retain_dicts(&mut self, mut keep: impl FnMut(&str) -> bool) { self.dict_keys.retain(|d, _| keep(d)); }
    pub fn clear_dict_keys(&mut self) { self.dict_keys.clear(); }

    pub(crate) fn from_parts(
        var_types: HashMap<String, TType>,
        dict_keys: HashMap<String, BTreeSet<String>>,
        excluded_int: BTreeSet<String>,
    ) -> Self
    {
        Self { var_types, dict_keys, excluded_int, watched_clean: BTreeSet::new() }
    }

    /// Atomically remove all facts referencing `name` (including `"name:{name}"` dict-key tokens).
    pub fn invalidate_var(&mut self, name: &str)
    {
        self.watched_clean.remove(name);
        self.var_types.remove(name);
        self.dict_keys.remove(name);
        self.excluded_int.remove(name);
        let token = format!("name:{name}");
        self.dict_keys.retain(|_, ks| { ks.remove(&token); !ks.is_empty() });
    }

    /// Apply a `nonlocal`/global write to `name`, always stripping `"name:{name}"` dict-key tokens
    /// (even for same-type writes) and checking `self.excluded_int` directly.
    /// Returns `true` if `name`'s narrowed type or `excluded_int` fact was invalidated.
    pub(crate) fn apply_outer_write(&mut self, name: &str, kind: WriteValKind, env: &TypeEnv) -> bool
    {
        self.watched_clean.remove(name);
        let token = format!("name:{name}");
        self.dict_keys.retain(|_, ks| { ks.remove(&token); !ks.is_empty() });
        let keep = match kind
        {
            WriteValKind::Prim(p) => self.var_types.get(name).is_some_and(|cur|
                is_assignable(&TType::Primitive(p), cur, env)
                    && !(p == Primitive::Int && self.excluded_int.contains(name))
            ),
            WriteValKind::Any => false,
        };
        if !keep
        {
            self.var_types.remove(name);
            self.dict_keys.remove(name);
            self.excluded_int.remove(name);
            return true;
        }
        false
    }

    /// Merge `extra` facts on top of `self`.
    pub fn combine(&self, extra: &Self) -> Self
    {
        if extra.is_empty() { return self.clone(); }
        let mut out = self.clone();
        for (k, v) in &extra.var_types { out.var_types.insert(k.clone(), v.clone()); }
        for (k, ks) in &extra.dict_keys { out.dict_keys.entry(k.clone()).or_default().extend(ks.iter().cloned()); }
        out.excluded_int.extend(extra.excluded_int.iter().cloned());
        out
    }
}
