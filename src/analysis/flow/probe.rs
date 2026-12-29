//! Unified speculative transaction rollback (`CheckContext::probe`).

use crate::analysis::check_ctx::CheckContext;

impl CheckContext
{
    /// Run `f` speculatively, committing its state changes only when zero new diagnostics were
    /// emitted AND `accept(&result, self)` returns `true`. Otherwise rolls back all mutable state.
    pub(crate) fn probe<R>(
        &mut self,
        accept: impl FnOnce(&R, &Self) -> bool,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Option<R>
    {
        let diag_len = self.diagnostics.len();
        let prev_expr_types = self.expr_types.clone();
        let prev_var_types = self.var_types.clone();
        let prev_flow = self.flow.clone();
        let prev_exhausted = self.exhausted_matches.clone();
        let prev_runtime = self.runtime_defined.clone();
        let prev_const_str = self.const_str_values.clone();
        let prev_loops = self.loop_frames.clone();
        let prev_scopes = self.scopes.clone();

        let res = f(self);
        if self.diagnostics.len() == diag_len && accept(&res, self)
        {
            return Some(res);
        }
        self.diagnostics.truncate(diag_len);
        self.expr_types = prev_expr_types;
        self.var_types = prev_var_types;
        self.flow = prev_flow;
        self.exhausted_matches = prev_exhausted;
        self.runtime_defined = prev_runtime;
        self.const_str_values = prev_const_str;
        self.loop_frames = prev_loops;
        self.scopes = prev_scopes;
        None
    }
}
