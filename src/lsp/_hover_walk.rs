//! AST statement, pattern, and expression span walker for LSP hover.

use crate::analysis::checker::CheckResult;
use crate::syntax::ast::{
    Comprehension, Expr, ExprKind, FStringPart, Pattern, PatternKind, Stmt, StmtKind, SubscriptSlice,
};
use crate::syntax::token::Span;

pub(super) struct WalkCtx<'a, 'b>
{
    pub res: &'a CheckResult,
    pub line: usize,
    pub col: usize,
    pub best: Option<(&'b Expr, (usize, usize))>,
}

fn span_size(s: Span) -> (usize, usize)
{
    let d_line = s.end_line.saturating_sub(s.line);
    let d_col = if s.end_line == s.line { s.end_col.saturating_sub(s.col) } else { s.end_col };
    (d_line, d_col)
}

impl<'a, 'b> WalkCtx<'a, 'b>
{
    fn stmts(&mut self, stmts: &'b [Stmt]) { for s in stmts { self.stmt(s); } }

    fn exprs(&mut self, exprs: &'b [Expr]) { for e in exprs { self.expr(e); } }

    /// Recursively walk `stmt` to update `best` with the smallest typed `Expr` covering `(line, col)`.
    pub(super) fn stmt(&mut self, stmt: &'b Stmt)
    {
        match &stmt.kind
        {
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v)
            | StmtKind::Return { value: Some(v) } | StmtKind::Raise { exc: Some(v) } => self.expr(v),
            StmtKind::Assign { target, value, .. } => { self.expr(target); self.expr(value); }
            StmtKind::If { test, body, orelse } => { self.expr(test); self.stmts(body); self.stmts(orelse); }
            StmtKind::While { test, body } => { self.expr(test); self.stmts(body); }
            StmtKind::For { target, iter_expr, body } => { self.expr(target); self.expr(iter_expr); self.stmts(body); }
            StmtKind::Try { body, handlers, finalbody } =>
            {
                self.stmts(body);
                for h in handlers
                {
                    if let Some(e) = &h.exc_type { self.expr(e); }
                    self.stmts(&h.body);
                }
                self.stmts(finalbody);
            }
            StmtKind::Match { subject, cases } =>
            {
                self.expr(subject);
                for c in cases
                {
                    self.pat(&c.pattern);
                    if let Some(g) = &c.guard { self.expr(g); }
                    self.stmts(&c.body);
                }
            }
            StmtKind::FuncDef { decorators, params, body, .. } =>
            {
                self.exprs(decorators);
                for p in params { if let Some(d) = &p.default { self.expr(d); } }
                self.stmts(body);
            }
            StmtKind::ClassDef { decorators, bases, body, .. } =>
            {
                self.exprs(decorators);
                self.exprs(bases);
                self.stmts(body);
            }
            _ => {}
        }
    }

    fn pat(&mut self, pat: &'b Pattern)
    {
        match &pat.kind
        {
            PatternKind::MatchAs { pattern: Some(p), .. } => self.pat(p),
            PatternKind::MatchValue(e) => self.expr(e),
            PatternKind::MatchOr(ps) | PatternKind::MatchSequence(ps) =>
            {
                for p in ps { self.pat(p); }
            }
            PatternKind::MatchMapping { keys, patterns, .. } =>
            {
                self.exprs(keys);
                for p in patterns { self.pat(p); }
            }
            PatternKind::MatchClass { cls, patterns, kwd_patterns, .. } =>
            {
                self.expr(cls);
                for p in patterns.iter().chain(kwd_patterns.iter()) { self.pat(p); }
            }
            _ => {}
        }
    }

    fn gens(&mut self, gens: &'b [Comprehension])
    {
        for g in gens
        {
            self.expr(&g.target);
            self.expr(&g.iter);
            self.exprs(&g.ifs);
        }
    }

    fn expr(&mut self, expr: &'b Expr)
    {
        let s = expr.span;
        let in_span = (s.line, s.col) <= (self.line, self.col) && (self.line, self.col) < (s.end_line, s.end_col);
        if in_span && self.res.expr_types.contains_key(&expr.id)
        {
            let sz = span_size(s);
            if self.best.is_none_or(|(_, b_sz)| sz < b_sz) { self.best = Some((expr, sz)); }
        }
        match &expr.kind
        {
            ExprKind::FString { parts } =>
            {
                for p in parts { if let FStringPart::Interp { expr: e, .. } = p { self.expr(e); } }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Attribute { value: operand, .. }
            | ExprKind::Lambda { body: operand, .. } | ExprKind::Await(operand) | ExprKind::Starred(operand) =>
            {
                self.expr(operand);
            }
            ExprKind::Binary { left, right, .. } => { self.expr(left); self.expr(right); }
            ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Set(values) | ExprKind::Tuple(values) =>
            {
                self.exprs(values);
            }
            ExprKind::Compare { left, comparators, .. } => { self.expr(left); self.exprs(comparators); }
            ExprKind::IfExp { test, body, orelse } => { self.expr(test); self.expr(body); self.expr(orelse); }
            ExprKind::Subscript { value, slice } =>
            {
                self.expr(value);
                match slice.as_ref()
                {
                    SubscriptSlice::Index(e) => self.expr(e),
                    SubscriptSlice::Slice { lower, upper, step } =>
                    {
                        for e in [lower, upper, step].into_iter().flatten() { self.expr(e); }
                    }
                }
            }
            ExprKind::Call { func, args, keywords } =>
            {
                self.expr(func);
                self.exprs(args);
                for (_, v) in keywords { self.expr(v); }
            }
            ExprKind::Dict(entries) =>
            {
                for (k, v) in entries
                {
                    if let Some(ke) = k { self.expr(ke); }
                    self.expr(v);
                }
            }
            ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators }
            | ExprKind::GeneratorExp { elt, generators } => { self.expr(elt); self.gens(generators); }
            ExprKind::DictComp { key, value, generators } =>
            {
                self.expr(key);
                self.expr(value);
                self.gens(generators);
            }
            _ => {}
        }
    }
}
