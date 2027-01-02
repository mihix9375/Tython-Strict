//! Statement and declaration AST node definitions for Tython.

use crate::syntax::_pattern_ast::Pattern;
use crate::syntax::ast::{Expr, NodeId, TypeNode};
use crate::syntax::token::Span;

/// Variable binding mutability kind (`const` vs `let`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind
{
    Const,
    Let,
}

/// Calling-convention kind of a function or method parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind
{
    PosOnly,
    PosOrKw,
    VarArgs,
    KwOnly,
    KwArgs,
}

/// Function or method parameter AST node.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamNode
{
    pub id: NodeId,
    pub name: String,
    pub kind: ParamKind,
    pub type_ann: Option<TypeNode>,
    pub default: Option<Expr>,
    pub span: Span,
}

/// Attribute declaration inside an interface or class.
#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceField
{
    pub id: NodeId,
    pub name: String,
    pub type_ann: TypeNode,
    pub optional: bool,
    pub is_private: bool,
    pub span: Span,
}

/// Method signature inside an interface.
#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceMethod
{
    pub id: NodeId,
    pub name: String,
    pub params: Vec<ParamNode>,
    pub ret: Option<TypeNode>,
    pub is_private: bool,
    pub span: Span,
}

/// Except handler inside a `try` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct TryHandler
{
    pub id: NodeId,
    pub exc_type: Option<Expr>,
    pub name: Option<String>,
    pub body: Vec<Stmt>,
    pub is_star: bool,
    pub span: Span,
}

/// Single `case` clause inside a `match` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchCase
{
    pub id: NodeId,
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

/// Single `context [as target]` item inside a `with` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct WithItem
{
    pub context: Expr,
    pub target: Option<Expr>,
}

/// Statement AST node with unique `NodeId` and 1-based `Span`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt
{
    pub id: NodeId,
    pub span: Span,
    pub kind: StmtKind,
}

/// All Tython statement variants.
#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind
{
    Import { names: Vec<(String, Option<String>)> },
    ImportFrom { module: String, names: Vec<(String, Option<String>)>, level: usize },
    TypeAlias
    {
        name: String,
        type_params: Vec<String>,
        type_param_specs: Vec<crate::syntax::TypeParamSpec>,
        value: TypeNode,
        is_private: bool,
    },
    InterfaceDef
    {
        name: String,
        type_params: Vec<String>,
        type_param_specs: Vec<crate::syntax::TypeParamSpec>,
        fields: Vec<InterfaceField>,
        methods: Vec<InterfaceMethod>,
        is_private: bool,
    },
    FuncDef
    {
        name: String,
        type_params: Vec<String>,
        type_param_specs: Vec<crate::syntax::TypeParamSpec>,
        params: Vec<ParamNode>,
        ret: Option<TypeNode>,
        body: Vec<Stmt>,
        decorators: Vec<Expr>,
        is_async: bool,
        is_private: bool,
    },
    ClassDef
    {
        name: String,
        type_params: Vec<String>,
        type_param_specs: Vec<crate::syntax::TypeParamSpec>,
        bases: Vec<Expr>,
        keywords: Vec<(Option<String>, Expr)>,
        fields: Vec<InterfaceField>,
        methods: Vec<Stmt>,
        body: Vec<Stmt>,
        decorators: Vec<Expr>,
        is_private: bool,
    },
    VarDecl
    {
        kind: VarKind,
        name: String,
        type_ann: Option<TypeNode>,
        value: Option<Expr>,
        is_private: bool,
    },
    VarUnpack
    {
        kind: VarKind,
        target: Expr,
        value: Expr,
        is_private: bool,
    },
    AnnAssign
    {
        target: Expr,
        type_ann: TypeNode,
        value: Option<Expr>,
    },
    Assign { target: Expr, value: Expr, op: Option<String> },
    AssignChain { targets: Vec<Expr>, value: Expr },
    Return { value: Option<Expr> },
    Raise { exc: Option<Expr>, cause: Option<Expr> },
    Assert { test: Expr, msg: Option<Expr> },
    Del { targets: Vec<Expr> },
    Global(Vec<String>),
    Nonlocal(Vec<String>),
    With { items: Vec<WithItem>, body: Vec<Stmt>, is_async: bool },
    If { test: Expr, body: Vec<Stmt>, orelse: Vec<Stmt> },
    While { test: Expr, body: Vec<Stmt>, orelse: Vec<Stmt> },
    For { target: Expr, iter_expr: Expr, body: Vec<Stmt>, orelse: Vec<Stmt>, is_async: bool },
    Try { body: Vec<Stmt>, handlers: Vec<TryHandler>, orelse: Vec<Stmt>, finalbody: Vec<Stmt> },
    Match { subject: Expr, cases: Vec<MatchCase> },
    ExprStmt(Expr),
    Pass,
    Break,
    Continue,
}

/// Root AST node for a single `.typy` source file.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleNode
{
    pub body: Vec<Stmt>,
}
