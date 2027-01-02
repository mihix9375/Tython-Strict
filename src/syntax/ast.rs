//! Core AST definitions for types, expressions, patterns, and statements.

use crate::syntax::token::Span;

pub use crate::syntax::_pattern_ast::{Pattern, PatternKind, SingletonVal};
pub use crate::syntax::_stmt_ast::{
    InterfaceField, InterfaceMethod, MatchCase, ModuleNode, ParamKind, ParamNode, Stmt, StmtKind,
    TryHandler, VarKind, WithItem,
};
pub use crate::syntax::_type_ast::{DictShapeField, TypeNode};

/// Monotonic AST node identifier allocated during parsing.
pub type NodeId = usize;

/// Segment inside a parsed f-string literal.
#[derive(Debug, Clone, PartialEq)]
pub enum FStringPart
{
    Literal(String),
    NamedUnicode(String),
    Interp
    {
        expr: Box<Expr>,
        conversion: Option<char>,
        fmt_spec: Option<String>,
        fmt_exprs: Vec<Expr>,
    },
}

/// Unary operator kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp { Neg, Pos, Not, BitNot }

/// Binary arithmetic and bitwise operator kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp
{
    Add, Sub, Mult, Div, FloorDiv, Mod, Pow,
    BitAnd, BitOr, BitXor, LShift, RShift, MatMult,
}

/// Boolean short-circuit operator kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOpKind { And, Or }

/// Comparison operator kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp { Eq, NotEq, Lt, LtE, Gt, GtE, Is, IsNot, In, NotIn }

/// Subscript index or slice expression.
#[derive(Debug, Clone, PartialEq)]
pub enum SubscriptSlice
{
    Index(Box<Expr>),
    Slice
    {
        lower: Option<Box<Expr>>,
        upper: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
    },
}

/// Single `for target in iter if ...` comprehension generator clause.
#[derive(Debug, Clone, PartialEq)]
pub struct Comprehension
{
    pub target: Expr,
    pub iter: Expr,
    pub ifs: Vec<Expr>,
    pub is_async: bool,
}

/// Expression AST node with unique `NodeId` and 1-based `Span`.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr
{
    pub id: NodeId,
    pub span: Span,
    pub kind: ExprKind,
}

/// All Tython expression variants.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind
{
    Bool(bool),
    Int(String),
    Float(f64),
    Complex(f64),
    Str(String),
    RawPyStr(String),
    Bytes(String),
    NoneLit,
    Ellipsis,
    FString { parts: Vec<FStringPart> },
    Name(String),
    Unary { op: UnaryOp, operand: Box<Expr> },
    Binary { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    BoolOp { op: BoolOpKind, values: Vec<Expr> },
    Compare { left: Box<Expr>, ops: Vec<CmpOp>, comparators: Vec<Expr> },
    IfExp { test: Box<Expr>, body: Box<Expr>, orelse: Box<Expr> },
    Attribute { value: Box<Expr>, attr: String },
    Subscript { value: Box<Expr>, slice: Box<SubscriptSlice> },
    Slice
    {
        lower: Option<Box<Expr>>,
        upper: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
    },
    Call { func: Box<Expr>, args: Vec<Expr>, keywords: Vec<(Option<String>, Expr)> },
    List(Vec<Expr>),
    Set(Vec<Expr>),
    Tuple(Vec<Expr>),
    Dict(Vec<(Option<Expr>, Expr)>),
    ListComp { elt: Box<Expr>, generators: Vec<Comprehension> },
    SetComp { elt: Box<Expr>, generators: Vec<Comprehension> },
    GeneratorExp { elt: Box<Expr>, generators: Vec<Comprehension> },
    DictComp { key: Box<Expr>, value: Box<Expr>, generators: Vec<Comprehension> },
    Lambda { params: Vec<ParamNode>, body: Box<Expr> },
    Await(Box<Expr>),
    Yield(Option<Box<Expr>>),
    YieldFrom(Box<Expr>),
    Starred(Box<Expr>),
    NamedExpr { target: String, value: Box<Expr> },
}
