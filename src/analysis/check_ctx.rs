//! Shared mutable checking context passed between statement and expression checkers.

use std::collections::{HashMap, HashSet};

use crate::analysis::decls::dataclass::DcAliases;
use crate::analysis::dep_order::ModuleDeps;
use crate::analysis::flow::{narrow_assigned_type, FlowState};
use crate::analysis::scope::{ScopeId, ScopeTable};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, NodeId};
use crate::syntax::token::Span;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::TType;

/// Tracks variables mutated and break-point flow snapshots inside an active loop (`#78`, `#100`, `#156`).
#[derive(Debug, Default, Clone)]
pub struct LoopFrame
{
    pub written: HashSet<String>,
    pub continue_unassigned: HashSet<String>,
    pub(crate) break_flows: Vec<FlowState>,
}

/// Saved context state when entering a function or method body.
pub struct FuncState
{
    pub scope: ScopeId, pub ret_type: Option<TType>, pub in_class: Option<String>,
    pub type_env: TypeEnv, pub in_func: bool, pub in_async: bool,
    pub in_staticmethod: bool, pub in_lambda: bool, pub fn_scope: ScopeId,
    pub fn_local_decls: HashSet<String>, pub fn_explicit_outer: HashSet<String>,
    pub loop_depth: usize, pub loop_frames: Vec<LoopFrame>, pub checking_top_level: bool,
    pub in_unreachable: bool, pub in_enum_init: bool,
    pub(crate) yield_ctx: Option<crate::analysis::decls::gen_check::YieldCtx>,
    pub(crate) flow: FlowState,
    pub(crate) closure_flow: crate::analysis::effects::ClosureFlow,
}

/// Carries lexical scope, encapsulated control-flow state, and output tables during checking.
pub struct CheckContext
{
    pub filename: String,
    pub scopes: ScopeTable,
    pub scope: ScopeId,
    pub type_env: TypeEnv,
    pub diagnostics: Vec<Diagnostic>,
    pub expr_types: HashMap<NodeId, TType>,
    pub var_types: HashMap<NodeId, TType>,
    pub(crate) flow: FlowState,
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
    pub runtime_defined: HashSet<String>,
    pub checking_top_level: bool,
    pub dc_aliases: DcAliases,
    pub module_deps: ModuleDeps,
    pub(crate) closure_flow: crate::analysis::effects::ClosureFlow,
    pub const_str_values: HashMap<String, String>,
    pub can_suppress_with: HashSet<NodeId>,
    pub in_unreachable: bool, pub in_enum_init: bool,
    pub(crate) yield_ctx: Option<crate::analysis::decls::gen_check::YieldCtx>,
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
            expr_types: HashMap::new(), var_types: HashMap::new(), flow: FlowState::default(),
            ret_type: None, in_class: None, exhausted_matches: HashSet::new(),
            in_func: false, in_async: false, in_staticmethod: false, in_lambda: false,
            fn_scope: scope, fn_local_decls: HashSet::new(), fn_explicit_outer: HashSet::new(),
            loop_depth: 0, loop_frames: Vec::new(),
            runtime_defined: HashSet::new(), checking_top_level: false,
            dc_aliases: DcAliases::default(), module_deps: ModuleDeps::default(),
            closure_flow: crate::analysis::effects::ClosureFlow::default(),
            const_str_values: HashMap::new(), can_suppress_with: HashSet::new(), in_unreachable: false, in_enum_init: false, yield_ctx: None,
        }
    }

    pub fn error(&mut self, line: usize, col: usize, code: &str, message: impl Into<String>) { self.diagnostics.push(Diagnostic::error(&self.filename, line, col, code, message)); }
    pub fn span_error(&mut self, span: Span, code: &str, message: impl Into<String>) { self.diagnostics.push(Diagnostic::error_span(&self.filename, span, code, message)); }
    pub fn span_error_hint(&mut self, span: Span, code: &str, message: impl Into<String>, hint: impl Into<String>) { self.diagnostics.push(Diagnostic::error_span(&self.filename, span, code, message).with_hint(hint)); }
    pub fn expr_error(&mut self, expr: &Expr, code: &str, message: impl Into<String>) { self.span_error(expr.span, code, message); }

    /// Look up a variable's narrowed type or declared symbol type.
    pub fn lookup_var(&self, name: &str) -> Option<TType>
    {
        if let Some(t) = self.flow.facts.var_type(name) { return Some(t.clone()); }
        self.scopes.lookup(self.scope, name).map(|sym| sym.ty.clone())
    }

    /// Record that `name` was written inside the active loop stack (`#78`, `#100`).
    pub fn record_loop_write(&mut self, name: &str)
    {
        for frame in &mut self.loop_frames { frame.written.insert(name.to_string()); }
    }

    /// Single-entry variable write hook maintaining `unassigned`, `fn_aliases`, `facts`, and loop writes.
    pub(crate) fn on_var_write(&mut self, name: &str, declared_ty: &TType, assigned_ty: &TType, alias_src: Option<&str>)
    {
        self.flow.unassigned.remove(name);
        if self.in_func
        {
            if let Some(src) = alias_src { self.flow.fn_aliases.insert(name.to_string(), src.to_string()); }
            else { self.flow.fn_aliases.remove(name); }
        }
        self.flow.facts.invalidate_var(name);
        if let Some(nt) = narrow_assigned_type(declared_ty, assigned_ty, &self.type_env)
        {
            self.flow.facts.set_var_type(name, nt);
        }
        self.record_loop_write(name);
    }

    /// Single-entry variable deletion hook maintaining `facts`, `fn_aliases`, `unassigned`, and loop writes.
    pub(crate) fn on_var_delete(&mut self, name: &str)
    {
        self.flow.facts.invalidate_var(name);
        self.flow.fn_aliases.remove(name);
        self.flow.unassigned.insert(name.to_string());
        self.record_loop_write(name);
    }

    /// Resolve a closure function alias chain inside the current `FlowState`.
    pub(crate) fn resolve_fn_alias<'a>(&'a self, mut name: &'a str) -> &'a str
    {
        for _ in 0..8
        {
            let Some(nxt) = self.flow.fn_aliases.get(name) else { break; };
            name = nxt.as_str();
        }
        name
    }

    pub fn is_dc_field(&self, name: &str) -> bool { self.dc_aliases.is_dc_field(name) }
    pub fn is_dc_mod(&self, name: &str) -> bool { self.dc_aliases.is_dc_mod(name) }
    pub fn child_scope(&mut self) -> ScopeId { self.scopes.child(self.scope) }

    /// Run `f` with temporary `facts` and `scope`, restoring previous state afterwards.
    pub fn with_facts_scope<R>(&mut self, scope: ScopeId, facts: crate::analysis::flow::NarrowFacts, f: impl FnOnce(&mut Self) -> R) -> R
    {
        let prev_scope = std::mem::replace(&mut self.scope, scope);
        let prev_facts = std::mem::replace(&mut self.flow.facts, facts);
        let out = f(self);
        self.scope = prev_scope;
        self.flow.facts = prev_facts;
        out
    }

    /// Enter a function or method body, returning the saved outer state.
    pub fn enter_func(&mut self, fn_scope: ScopeId, ret_type: TType, in_class: Option<String>, local_env: TypeEnv) -> FuncState
    {
        FuncState
        {
            scope: std::mem::replace(&mut self.scope, fn_scope), ret_type: self.ret_type.replace(ret_type),
            in_class: std::mem::replace(&mut self.in_class, in_class), type_env: std::mem::replace(&mut self.type_env, local_env),
            in_func: std::mem::replace(&mut self.in_func, true), in_async: std::mem::replace(&mut self.in_async, false),
            in_staticmethod: std::mem::replace(&mut self.in_staticmethod, false), in_lambda: std::mem::replace(&mut self.in_lambda, false),
            fn_scope: std::mem::replace(&mut self.fn_scope, fn_scope), fn_local_decls: std::mem::take(&mut self.fn_local_decls),
            fn_explicit_outer: std::mem::take(&mut self.fn_explicit_outer), loop_depth: std::mem::replace(&mut self.loop_depth, 0),
            loop_frames: std::mem::take(&mut self.loop_frames), checking_top_level: std::mem::replace(&mut self.checking_top_level, false),
            in_unreachable: std::mem::replace(&mut self.in_unreachable, false), in_enum_init: std::mem::replace(&mut self.in_enum_init, false),
            yield_ctx: self.yield_ctx.take(), flow: std::mem::take(&mut self.flow), closure_flow: std::mem::take(&mut self.closure_flow),
        }
    }

    /// Restore outer state after checking a function or method body.
    pub fn exit_func(&mut self, prev: FuncState)
    {
        self.scope = prev.scope; self.ret_type = prev.ret_type; self.in_class = prev.in_class;
        self.type_env = prev.type_env; self.in_func = prev.in_func; self.in_async = prev.in_async;
        self.in_staticmethod = prev.in_staticmethod; self.in_lambda = prev.in_lambda;
        self.fn_scope = prev.fn_scope; self.fn_local_decls = prev.fn_local_decls;
        self.fn_explicit_outer = prev.fn_explicit_outer;
        self.loop_depth = prev.loop_depth; self.loop_frames = prev.loop_frames;
        self.checking_top_level = prev.checking_top_level; self.in_unreachable = prev.in_unreachable; self.in_enum_init = prev.in_enum_init; self.yield_ctx = prev.yield_ctx;
        self.flow = prev.flow; self.closure_flow = prev.closure_flow;
    }
}
