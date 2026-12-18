//! Top-level recursive-descent statement and block parser for Tython.

use crate::diagnostics::Diagnostic;
use crate::syntax::_class_parser::parse_class_def;
use crate::syntax::_ctrl_parser::{parse_for, parse_if, parse_try, parse_while};
use crate::syntax::_decl_parser::parse_interface;
use crate::syntax::_func_parser::parse_func_def;
use crate::syntax::_match_parser::{is_match_header, parse_match};
use crate::syntax::_simple_stmt::parse_simple_stmt;
use crate::syntax::_vis_decl::{split_visibility, with_private};
use crate::syntax::ast::{Expr, ModuleNode, NodeId, Stmt};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::token::{Token, TokenKind};

/// Token-driven statement and block parser.
pub(super) struct Parser<'a>
{
    pub tokens: &'a [Token],
    pub filename: &'a str,
    pub pos: usize,
    pub next_id: NodeId,
}

impl<'a> Parser<'a>
{
    pub fn new(tokens: &'a [Token], filename: &'a str) -> Self
    {
        Self { tokens, filename, pos: 0, next_id: 0 }
    }

    pub fn alloc(&mut self) -> NodeId
    {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn at_end(&self) -> bool
    {
        self.pos >= self.tokens.len() || matches!(self.tokens[self.pos].kind, TokenKind::Eof)
    }

    pub fn at_dedent(&self) -> bool
    {
        self.pos < self.tokens.len() && matches!(self.tokens[self.pos].kind, TokenKind::Dedent)
    }

    pub fn peek_lexeme(&self) -> &str
    {
        self.tokens.get(self.pos).map_or("", |t| t.lexeme.as_str())
    }

    pub fn expect_indent(&mut self) -> Result<(), Vec<Diagnostic>>
    {
        if self.pos >= self.tokens.len() || !matches!(self.tokens[self.pos].kind, TokenKind::Indent)
        {
            let tok = &self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))];
            return Err(vec![Diagnostic::error(self.filename, tok.span.line, tok.span.col, "TY001", "Expected indented block")]);
        }
        self.pos += 1;
        Ok(())
    }

    pub fn consume_dedent(&mut self) -> bool
    {
        if self.at_dedent()
        {
            self.pos += 1;
            true
        }
        else { false }
    }

    fn scan_line_end(&self) -> Result<usize, Vec<Diagnostic>>
    {
        if self.at_end() || self.at_dedent()
        {
            let tok = &self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))];
            return Err(vec![Diagnostic::error(self.filename, tok.span.line, tok.span.col, "TY001", "Unexpected end of block")]);
        }
        if matches!(self.tokens[self.pos].kind, TokenKind::Indent)
        {
            let tok = &self.tokens[self.pos];
            return Err(vec![Diagnostic::error(self.filename, tok.span.line, tok.span.col, "TY001", "Unexpected indentation")]);
        }
        let mut idx = self.pos;
        while idx < self.tokens.len()
            && !matches!(self.tokens[idx].kind, TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof)
        {
            if matches!(self.tokens[idx].kind, TokenKind::Indent)
            {
                let tok = &self.tokens[idx];
                return Err(vec![Diagnostic::error(self.filename, tok.span.line, tok.span.col, "TY001", "Unexpected indent")]);
            }
            idx += 1;
        }
        Ok(idx)
    }

    pub fn peek_line(&self) -> Result<&'a [Token], Vec<Diagnostic>>
    {
        let end = self.scan_line_end()?;
        Ok(&self.tokens[self.pos..end])
    }

    pub fn read_logical_line(&mut self) -> Result<&'a [Token], Vec<Diagnostic>>
    {
        let end = self.scan_line_end()?;
        let slice = &self.tokens[self.pos..end];
        let has_nl = end < self.tokens.len() && matches!(self.tokens[end].kind, TokenKind::Newline);
        self.pos = end + usize::from(has_nl);
        Ok(slice)
    }

    pub fn parse_module(&mut self) -> Result<ModuleNode, Vec<Diagnostic>>
    {
        let mut body = Vec::new();
        while !self.at_end() { body.push(self.parse_stmt()?); }
        Ok(ModuleNode { body })
    }

    pub fn parse_suite(&mut self, inline: &[Token]) -> Result<Vec<Stmt>, Vec<Diagnostic>>
    {
        if !inline.is_empty() { return Ok(vec![parse_simple_stmt(self, inline)?]); }
        self.expect_indent()?;
        let mut stmts = Vec::new();
        while !self.consume_dedent() { stmts.push(self.parse_stmt()?); }
        Ok(stmts)
    }

    pub fn parse_stmt(&mut self) -> Result<Stmt, Vec<Diagnostic>>
    {
        let mut decorators: Vec<Expr> = Vec::new();
        while !self.at_end() && !self.at_dedent() && self.peek_lexeme() == "@"
        {
            let dec_toks = self.read_logical_line()?.to_vec();
            if dec_toks.len() < 2
            {
                return Err(vec![Diagnostic::error(self.filename, dec_toks[0].span.line, dec_toks[0].span.col, "TY001", "Empty decorator")]);
            }
            decorators.push(parse_expr(&dec_toks[1..], self.filename, &mut self.next_id)?);
        }
        let line_toks = self.read_logical_line()?.to_vec();
        let (vis, mod_toks) = split_visibility(&line_toks);
        let is_priv = vis == Some("private");
        let span = line_toks[0].span;
        let kw = mod_toks[0].lexeme.as_str();

        if kw == "async" && mod_toks.get(1).is_some_and(|t| t.lexeme == "def")
        {
            return Ok(with_private(parse_func_def(self, &mod_toks[1..], decorators, true, span)?, is_priv));
        }
        if kw == "def"
        {
            return Ok(with_private(parse_func_def(self, mod_toks, decorators, false, span)?, is_priv));
        }
        if kw == "class"
        {
            return Ok(with_private(parse_class_def(self, mod_toks, decorators, span)?, is_priv));
        }
        if !decorators.is_empty()
        {
            return Err(vec![Diagnostic::error(self.filename, span.line, span.col, "TY001", "Decorators only apply to def or class")]);
        }
        if kw == "interface" && mod_toks.get(1).is_some_and(|t| matches!(t.kind, TokenKind::Ident(_)))
        {
            return Ok(with_private(parse_interface(self, mod_toks, span)?, is_priv));
        }
        if vis.is_none()
        {
            match kw
            {
                "if" => return parse_if(self, &line_toks, span),
                "while" => return parse_while(self, &line_toks, span),
                "for" => return parse_for(self, &line_toks, span),
                "try" => return parse_try(self, &line_toks, span),
                _ if is_match_header(&line_toks) => return parse_match(self, &line_toks, span),
                "elif" | "else" | "except" | "finally" =>
                {
                    return Err(vec![Diagnostic::error(self.filename, span.line, span.col, "TY001", format!("Unexpected '{kw}' without matching header"))]);
                }
                _ => {}
            }
        }
        parse_simple_stmt(self, &line_toks)
    }
}
