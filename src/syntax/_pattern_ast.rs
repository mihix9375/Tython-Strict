//! Pattern-matching AST nodes for Tython `match`/`case` statements.

use crate::syntax::ast::{Expr, NodeId};
use crate::syntax::token::Span;

/// Singleton value matched by `PatternKind::MatchSingleton`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingletonVal
{
    None,
    Bool(bool),
}

/// Pattern AST node for `case` clauses.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern
{
    pub id: NodeId,
    pub span: Span,
    pub kind: PatternKind,
}

/// Pattern variants mirroring Python 3.12 structural pattern matching.
#[derive(Debug, Clone, PartialEq)]
pub enum PatternKind
{
    MatchAs
    {
        pattern: Option<Box<Pattern>>,
        name: Option<String>,
    },
    MatchSingleton(SingletonVal),
    MatchValue(Box<Expr>),
    MatchOr(Vec<Pattern>),
    MatchSequence(Vec<Pattern>),
    MatchMapping
    {
        keys: Vec<Expr>,
        patterns: Vec<Pattern>,
        rest: Option<String>,
    },
    MatchClass
    {
        cls: Box<Expr>,
        patterns: Vec<Pattern>,
        kwd_attrs: Vec<String>,
        kwd_patterns: Vec<Pattern>,
    },
    MatchStar(Option<String>),
}
