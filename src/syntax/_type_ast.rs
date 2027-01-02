//! Type-annotation AST node definitions for Tython.

use crate::syntax::ast::NodeId;
use crate::syntax::token::Span;
use crate::types::LiteralVal;

/// Single field in an inline dict shape `{ "k"?: T }`.
#[derive(Debug, Clone, PartialEq)]
pub struct DictShapeField
{
    pub id: NodeId,
    pub key: String,
    pub type_node: TypeNode,
    pub required: bool,
    pub span: Span,
}

/// Parsed type-annotation syntax node.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeNode
{
    Named
    {
        id: NodeId,
        name: String,
        args: Vec<TypeNode>,
        span: Span,
    },
    Literal
    {
        id: NodeId,
        value: LiteralVal,
        span: Span,
    },
    Union
    {
        id: NodeId,
        members: Vec<TypeNode>,
        span: Span,
    },
    DictShape
    {
        id: NodeId,
        fields: Vec<DictShapeField>,
        span: Span,
    },
    Callable
    {
        id: NodeId,
        params: Vec<TypeNode>,
        ret: Box<TypeNode>,
        span: Span,
    },
    Annotated
    {
        id: NodeId,
        inner: Box<TypeNode>,
        meta: Vec<crate::syntax::ast::Expr>,
        span: Span,
    },
    Ellipsis
    {
        id: NodeId,
        span: Span,
    },
    EmptyTuple
    {
        id: NodeId,
        span: Span,
    },
}

impl TypeNode
{
    /// Return the unique `NodeId` of this type node.
    pub fn id(&self) -> NodeId
    {
        match self
        {
            Self::Named { id, .. }
            | Self::Literal { id, .. }
            | Self::Union { id, .. }
            | Self::DictShape { id, .. }
            | Self::Callable { id, .. }
            | Self::Annotated { id, .. }
            | Self::Ellipsis { id, .. }
            | Self::EmptyTuple { id, .. } => *id,
        }
    }

    /// Return the source `Span` of this type node.
    pub fn span(&self) -> Span
    {
        match self
        {
            Self::Named { span, .. }
            | Self::Literal { span, .. }
            | Self::Union { span, .. }
            | Self::DictShape { span, .. }
            | Self::Callable { span, .. }
            | Self::Annotated { span, .. }
            | Self::Ellipsis { span, .. }
            | Self::EmptyTuple { span, .. } => *span,
        }
    }
}
