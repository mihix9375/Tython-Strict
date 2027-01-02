//! AST statement, pattern, and iterative expression span walker for LSP hover.

use crate::analysis::checker::CheckResult;
use crate::syntax::ast::{
    Comprehension, Expr, ExprKind, FStringPart, Pattern, PatternKind, Stmt, StmtKind,
    SubscriptSlice,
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

fn push_gens<'b>(gens: &'b [Comprehension], stack: &mut Vec<&'b Expr>)
{
    for g in gens
    {
        stack.push(&g.target);
        stack.push(&g.iter);
        stack.extend(g.ifs.iter());
    }
}

impl<'a, 'b> WalkCtx<'a, 'b>
{
    fn stmts(&mut self, stmts: &'b [Stmt]) { for s in stmts { self.stmt(s); } }

    fn exprs(&mut self, exprs: &'b [Expr]) { for e in exprs { self.expr(e); } }

    /// Walk `stmt` to update `best` with the smallest typed `Expr` covering `(line, col)`.
    pub(super) fn stmt(&mut self, stmt: &'b Stmt)
    {
        match &stmt.kind
        {
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v)
            | StmtKind::Return { value: Some(v) } => self.expr(v),
            StmtKind::VarUnpack { target, value, .. } => { self.expr(target); self.expr(value); }
            StmtKind::AnnAssign { target, value, .. } => { self.expr(target); if let Some(v) = value { self.expr(v); } }
            StmtKind::Raise { exc, cause } =>
            {
                if let Some(e) = exc { self.expr(e); }
                if let Some(c) = cause { self.expr(c); }
            }
            StmtKind::Assert { test, msg } => { self.expr(test); if let Some(m) = msg { self.expr(m); } }
            StmtKind::Del { targets } => self.exprs(targets),
            StmtKind::Assign { target, value, .. } => { self.expr(target); self.expr(value); }
            StmtKind::AssignChain { targets, value } => { self.exprs(targets); self.expr(value); }
            StmtKind::With { items, body, .. } =>
            {
                for it in items { self.expr(&it.context); if let Some(t) = &it.target { self.expr(t); } }
                self.stmts(body);
            }
            StmtKind::If { test, body, orelse } => { self.expr(test); self.stmts(body); self.stmts(orelse); }
            StmtKind::While { test, body, orelse } => { self.expr(test); self.stmts(body); self.stmts(orelse); }
            StmtKind::For { target, iter_expr, body, orelse, .. } =>
            {
                self.expr(target); self.expr(iter_expr); self.stmts(body); self.stmts(orelse);
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                self.stmts(body);
                for h in handlers { if let Some(e) = &h.exc_type { self.expr(e); } self.stmts(&h.body); }
                self.stmts(orelse); self.stmts(finalbody);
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
            StmtKind::ClassDef { decorators, bases, keywords, body, .. } => { self.exprs(decorators); self.exprs(bases); for (_, v) in keywords { self.expr(v); } self.stmts(body); }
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

    fn expr(&mut self, root: &'b Expr)
    {
        let mut stack = vec![root];
        while let Some(expr) = stack.pop()
        {
            let s = expr.span;
            let in_span = (s.line, s.col) <= (self.line, self.col)
                && (self.line, self.col) < (s.end_line, s.end_col);
            if in_span && self.res.expr_types.contains_key(&expr.id)
            {
                let sz = span_size(s);
                if self.best.is_none_or(|(_, b_sz)| sz < b_sz) { self.best = Some((expr, sz)); }
            }
            match &expr.kind
            {
                ExprKind::FString { parts } =>
                {
                    for p in parts { if let FStringPart::Interp { expr: e, .. } = p { stack.push(e); } }
                }
                ExprKind::Unary { operand, .. } | ExprKind::Attribute { value: operand, .. }
                | ExprKind::Lambda { body: operand, .. } | ExprKind::Await(operand)
                | ExprKind::Yield(Some(operand)) | ExprKind::YieldFrom(operand)
                | ExprKind::Starred(operand) | ExprKind::NamedExpr { value: operand, .. } => stack.push(operand),
                ExprKind::Binary { left, right, .. } => { stack.push(right); stack.push(left); }
                ExprKind::BoolOp { values, .. } | ExprKind::List(values)
                | ExprKind::Set(values) | ExprKind::Tuple(values) => stack.extend(values.iter()),
                ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
                ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
                ExprKind::Slice { lower, upper, step } => for e in [lower, upper, step].into_iter().flatten() { stack.push(e); },
                ExprKind::Subscript { value, slice } =>
                {
                    stack.push(value);
                    match slice.as_ref()
                    {
                        SubscriptSlice::Index(e) => stack.push(e),
                        SubscriptSlice::Slice { lower, upper, step } =>
                        {
                            for e in [lower, upper, step].into_iter().flatten() { stack.push(e); }
                        }
                    }
                }
                ExprKind::Call { func, args, keywords } =>
                {
                    stack.push(func);
                    stack.extend(args.iter());
                    for (_, v) in keywords { stack.push(v); }
                }
                ExprKind::Dict(entries) =>
                {
                    for (k, v) in entries { if let Some(ke) = k { stack.push(ke); } stack.push(v); }
                }
                ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators }
                | ExprKind::GeneratorExp { elt, generators } => { stack.push(elt); push_gens(generators, &mut stack); }
                ExprKind::DictComp { key, value, generators } =>
                {
                    stack.push(key);
                    stack.push(value);
                    push_gens(generators, &mut stack);
                }
                _ => {}
            }
        }
    }
}
