//! Shared token cursor and NodeId allocator for recursive-descent parsers.

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::NodeId;
use crate::syntax::token::{Span, Token};

/// Cursor over a token slice with monotonic `NodeId` allocation.
pub(super) struct TokCursor<'a>
{
    pub tokens: &'a [Token],
    pub filename: &'a str,
    pub pos: usize,
    pub next_id: &'a mut NodeId,
    pub eof_msg: &'static str,
}

impl<'a> TokCursor<'a>
{
    pub fn new(
        tokens: &'a [Token],
        filename: &'a str,
        next_id: &'a mut NodeId,
        eof_msg: &'static str,
    ) -> Self
    {
        Self { tokens, filename, pos: 0, next_id, eof_msg }
    }

    pub fn alloc(&mut self) -> NodeId
    {
        let id = *self.next_id;
        *self.next_id += 1;
        id
    }

    pub fn err(&self, tok: &Token, msg: impl Into<String>) -> Diagnostic
    {
        Diagnostic::error(self.filename, tok.span.line, tok.span.col, "TY001", msg)
    }

    pub fn at_end(&self) -> bool
    {
        self.pos >= self.tokens.len()
    }

    pub fn peek_opt(&self) -> Option<&'a Token>
    {
        self.tokens.get(self.pos)
    }

    pub fn peek(&self) -> Result<&'a Token, Vec<Diagnostic>>
    {
        if self.pos >= self.tokens.len()
        {
            if let Some(last) = self.tokens.last()
            {
                return Err(vec![self.err(last, self.eof_msg)]);
            }
            return Err(vec![Diagnostic::error(self.filename, 1, 1, "TY001", self.eof_msg)]);
        }
        Ok(&self.tokens[self.pos])
    }

    pub fn prev_span(&self) -> Span
    {
        if self.pos > 0 { self.tokens[self.pos - 1].span }
        else if let Some(first) = self.tokens.first() { first.span }
        else { Span::point(1, 1) }
    }

    pub fn advance(&mut self) -> Result<&'a Token, Vec<Diagnostic>>
    {
        let tok = self.peek()?;
        self.pos += 1;
        Ok(tok)
    }

    pub fn match_op(&mut self, op: &str) -> bool
    {
        if self.tokens.get(self.pos).is_some_and(|t| t.is_op(op))
        {
            self.pos += 1;
            true
        }
        else { false }
    }

    pub fn match_ident(&mut self, kw: &str) -> bool
    {
        if self.tokens.get(self.pos).is_some_and(|t| t.is_ident(kw))
        {
            self.pos += 1;
            true
        }
        else { false }
    }

    pub fn expect_op(&mut self, op: &str) -> Result<(), Vec<Diagnostic>>
    {
        let tok = self.peek()?;
        if !tok.is_op(op)
        {
            return Err(vec![self.err(tok, format!("Expected '{op}', got '{}'", tok.lexeme))]);
        }
        self.pos += 1;
        Ok(())
    }

    pub fn delimited<T, F>(&mut self, closing: &str, mut item_fn: F) -> Result<Vec<T>, Vec<Diagnostic>>
    where
        F: FnMut(&mut Self) -> Result<T, Vec<Diagnostic>>,
    {
        let mut items = Vec::new();
        while !self.match_op(closing)
        {
            items.push(item_fn(self)?);
            if !self.match_op(",")
            {
                self.expect_op(closing)?;
                break;
            }
        }
        Ok(items)
    }
}
