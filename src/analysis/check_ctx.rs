//! Shared mutable checking context passed between statement and expression checkers.

use std::collections::{HashMap, HashSet};

use crate::analysis::_dataclass::DcAliases;
use crate::analysis::_order_check::ModuleDeps;
use crate::analysis::narrowing::{empty_facts, NarrowFacts};
use crate::analysis::scope::{ScopeId, ScopeTable};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, NodeId};
use crate::syntax::token::Span;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::TType;

/// Tracks variables mutated and break-point flow snapshots inside an active loop (`#78`, `#100`, `#156`).
#[derive(Debug, Default)]
pub struct LoopFrame
{
    pub written: HashSet<String>,
    pub had_break: bool,
    pub continue_unassigned: HashSet<String>,
    pub(crate) break_flows: Vec<crate::analysis::_flow_merge::FlowState>,
}

/// Saved context state when entering a function or method body.
pub struct FuncState
{
    pub scope: ScopeId, pub facts: NarrowFacts, pub ret_type: Option<TType>,
    pub in_class: Option<String>, pub type_env: TypeEnv,
    pub in_func: bool, pub in_async: bool, pub in_staticmethod: bool, pub in_lambda: bool,
    pub fn_scope: ScopeId, pub fn_local_decls: HashSet<String>, pub fn_explicit_outer: HashSet<String>,
    pub loop_depth: usize, pub loop_frames: Vec<LoopFrame>,
    pub unassigned: HashSet<String>, pub maybe_unbound: HashSet<String>,
    pub checking_top_level: bool,
    pub nonlocal_writers: HashMap<String, HashSet<String>>, pub all_nonlocal_mutated: HashSet<String>,
}

/// Carries lexical scope, narrowing facts, and output tables during checking.
pub struct CheckContext
{
    pub filename: String,
    pub scopes: ScopeTable,
    pub scope: ScopeId,
    pub type_env: TypeEnv,
    pub diagnostics: Vec<Diagnostic>,
    pub expr_types: HashMap<NodeId, TType>,
    pub var_types: HashMap<NodeId, TType>,
    pub facts: NarrowFacts,
    pub ret_type: Option<TType>,
    pub in_class: Option<String>,
    pub exhausted_matches: HashSet<NodeId>,
    pub in_func: bool,
    pub in_async: bool,
    pub in_staticmethod: bool,
    pub in_lambda: bool,
    pub fn_scope: ScopeId,
    pub fn_local_decls: HashSet<String>,
    pub fn_explicit_outer: HashSet<String>,
    pub loop_depth: usize,
    pub loop_frames: Vec<LoopFrame>,
    pub unassigned: HashSet<String>,
    pub maybe_unbound: HashSet<String>,
    pub runtime_defined: HashSet<String>,
    pub checking_top_level: bool,
    pub dc_aliases: DcAliases,
    pub module_deps: ModuleDeps,
    pub nonlocal_writers: HashMap<String, HashSet<String>>,
    pub all_nonlocal_mutated: HashSet<String>,
    pub const_str_values: HashMap<String, String>,
}

impl CheckContext
{
    /// Construct a new `CheckContext` initialized from binder outputs.
    pub fn new(
        filename: impl Into<String>, scopes: ScopeTable, scope: ScopeId,
        type_env: TypeEnv, diagnostics: Vec<Diagnostic>,
    ) -> Self
    {
        Self
        {
            filename: filename.into(), scopes, scope, type_env, diagnostics,
            expr_types: HashMap::new(), var_types: HashMap::new(), facts: empty_facts(),
            ret_type: None, in_class: None, exhausted_matches: HashSet::new(),
            in_func: false, in_async: false, in_staticmethod: false, in_lambda: false,
            fn_scope: scope, fn_local_decls: HashSet::new(), fn_explicit_outer: HashSet::new(),
            loop_depth: 0, loop_frames: Vec::new(),
            unassigned: HashSet::new(), maybe_unbound: HashSet::new(),
            runtime_defined: HashSet::new(), checking_top_level: false,
            dc_aliases: DcAliases::default(), module_deps: ModuleDeps::default(),
            nonlocal_writers: HashMap::new(), all_nonlocal_mutated: HashSet::new(),
            const_str_values: HashMap::new(),
        }
    }

    /// Record a diagnostic at a 1-based line and column.
    pub fn error(&mut self, line: usize, col: usize, code: &str, message: impl Into<String>)
    {
        self.diagnostics.push(Diagnostic::error(&self.filename, line, col, code, message));
    }

    /// Record a diagnostic at a `Span`'s start line and column.
    pub fn span_error(&mut self, span: Span, code: &str, message: impl Into<String>)
    {
        self.error(span.line, span.col, code, message);
    }

    /// Record a diagnostic at an expression AST node's source position.
    pub fn expr_error(&mut self, expr: &Expr, code: &str, message: impl Into<String>)
    {
        self.span_error(expr.span, code, message);
    }

    /// Look up a variable's narrowed type or declared symbol type.
    pub fn lookup_var(&self, name: &str) -> Option<TType>
    {
        if let Some(t) = self.facts.var_types.get(name) { return Some(t.clone()); }
        self.scopes.lookup(self.scope, name).map(|sym| sym.ty.clone())
    }

    /// Record that `name` was written inside the active loop stack (`#78`, `#100`).
    pub fn record_loop_write(&mut self, name: &str)
    {
        for frame in &mut self.loop_frames { frame.written.insert(name.to_string()); }
    }

    /// Clear tracked dict-key presence facts after a mutating/unknown call or `del` (`#106`).
    pub fn clear_dict_keys(&mut self) { self.facts.dict_keys.clear(); }

    pub fn is_dc_field(&self, name: &str) -> bool { self.dc_aliases.is_dc_field(name) }
    pub fn is_dc_mod(&self, name: &str) -> bool { self.dc_aliases.is_dc_mod(name) }

    /// Allocate a new child lexical scope under the current scope.
    pub fn child_scope(&mut self) -> ScopeId { self.scopes.child(self.scope) }

    /// Run `f` with temporary `facts` and `scope`, restoring previous state afterwards.
    pub fn with_facts_scope<R>(&mut self, scope: ScopeId, facts: NarrowFacts, f: impl FnOnce(&mut Self) -> R) -> R
    {
        let prev_scope = std::mem::replace(&mut self.scope, scope);
        let prev_facts = std::mem::replace(&mut self.facts, facts);
        let out = f(self);
        self.scope = prev_scope;
        self.facts = prev_facts;
        out
    }

    /// Enter a function or method body, returning the saved outer state.
    pub fn enter_func(&mut self, fn_scope: ScopeId, ret_type: TType, in_class: Option<String>, local_env: TypeEnv) -> FuncState
    {
        FuncState
        {
            scope: std::mem::replace(&mut self.scope, fn_scope),
            facts: std::mem::replace(&mut self.facts, empty_facts()),
            ret_type: self.ret_type.replace(ret_type),
            in_class: std::mem::replace(&mut self.in_class, in_class),
            type_env: std::mem::replace(&mut self.type_env, local_env),
            in_func: std::mem::replace(&mut self.in_func, true),
            in_async: std::mem::replace(&mut self.in_async, false),
            in_staticmethod: std::mem::replace(&mut self.in_staticmethod, false),
            in_lambda: std::mem::replace(&mut self.in_lambda, false),
            fn_scope: std::mem::replace(&mut self.fn_scope, fn_scope),
            fn_local_decls: std::mem::take(&mut self.fn_local_decls),
            fn_explicit_outer: std::mem::take(&mut self.fn_explicit_outer),
            loop_depth: std::mem::replace(&mut self.loop_depth, 0),
            loop_frames: std::mem::take(&mut self.loop_frames),
            unassigned: std::mem::take(&mut self.unassigned),
            maybe_unbound: std::mem::take(&mut self.maybe_unbound),
            checking_top_level: std::mem::replace(&mut self.checking_top_level, false),
            nonlocal_writers: std::mem::take(&mut self.nonlocal_writers),
            all_nonlocal_mutated: std::mem::take(&mut self.all_nonlocal_mutated),
        }
    }

    /// Restore outer state after checking a function or method body.
    pub fn exit_func(&mut self, prev: FuncState)
    {
        self.scope = prev.scope;
        self.facts = prev.facts;
        self.ret_type = prev.ret_type;
        self.in_class = prev.in_class;
        self.type_env = prev.type_env;
        self.in_func = prev.in_func;
        self.in_async = prev.in_async;
        self.in_staticmethod = prev.in_staticmethod; self.in_lambda = prev.in_lambda;
        self.fn_scope = prev.fn_scope; self.fn_local_decls = prev.fn_local_decls;
        self.fn_explicit_outer = prev.fn_explicit_outer;
        self.loop_depth = prev.loop_depth; self.loop_frames = prev.loop_frames;
        self.unassigned = prev.unassigned; self.maybe_unbound = prev.maybe_unbound;
        self.checking_top_level = prev.checking_top_level;
        self.nonlocal_writers = prev.nonlocal_writers; self.all_nonlocal_mutated = prev.all_nonlocal_mutated;
    }
}
