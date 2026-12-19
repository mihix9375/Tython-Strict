//! Top-level recursive-descent statement and block parser for Tython.

use crate::diagnostics::Diagnostic;
use crate::syntax::_class_parser::parse_class_def;
use crate::syntax::_ctrl_parser::{parse_for, parse_if, parse_while};
use crate::syntax::_decl_parser::parse_interface;
use crate::syntax::_func_parser::parse_func_def;
use crate::syntax::_match_parser::{is_match_header, parse_match};
use crate::syntax::_simple_stmt::parse_simple_stmts;
use crate::syntax::_tok_cursor::MAX_NESTING_DEPTH;
use crate::syntax::_try_parser::parse_try;
use crate::syntax::_vis_decl::{split_visibility, with_private};
use crate::syntax::_with_parser::parse_with;
use crate::syntax::ast::{Expr, ModuleNode, NodeId, Stmt};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::token::{Span, Token, TokenKind};

/// Token-driven statement and block parser.
pub(super) struct Parser<'a>
{
    pub tokens: &'a [Token],
    pub filename: &'a str,
    pub pos: usize,
    pub next_id: NodeId,
    pub depth: usize,
}

impl<'a> Parser<'a>
{
    pub fn new(tokens: &'a [Token], filename: &'a str) -> Self
    {
        Self { tokens, filename, pos: 0, next_id: 0, depth: 0 }
    }

    pub fn alloc(&mut self) -> NodeId { let id = self.next_id; self.next_id += 1; id }

    pub fn at_end(&self) -> bool { self.pos >= self.tokens.len() || matches!(self.tokens[self.pos].kind, TokenKind::Eof) }

    pub fn at_dedent(&self) -> bool { self.pos < self.tokens.len() && matches!(self.tokens[self.pos].kind, TokenKind::Dedent) }

    pub fn peek_lexeme(&self) -> &str { self.tokens.get(self.pos).map_or("", |t| t.lexeme.as_str()) }

    fn err(&self, span: Span, msg: impl Into<String>) -> Vec<Diagnostic>
    {
        vec![Diagnostic::error(self.filename, span.line, span.col, "TY001", msg)]
    }

    pub fn enter_depth(&mut self, span: Span) -> Result<(), Vec<Diagnostic>>
    {
        if self.depth >= MAX_NESTING_DEPTH { return Err(self.err(span, "Maximum nesting depth exceeded")); }
        self.depth += 1;
        Ok(())
    }

    pub fn exit_depth(&mut self) { self.depth = self.depth.saturating_sub(1); }

    pub fn expect_indent(&mut self) -> Result<(), Vec<Diagnostic>>
    {
        if self.pos >= self.tokens.len() || !matches!(self.tokens[self.pos].kind, TokenKind::Indent)
        {
            let tok = &self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))];
            return Err(self.err(tok.span, "Expected indented block"));
        }
        self.pos += 1;
        Ok(())
    }

    pub fn consume_dedent(&mut self) -> bool { if self.at_dedent() { self.pos += 1; true } else { false } }

    fn scan_line_end(&self) -> Result<usize, Vec<Diagnostic>>
    {
        if self.at_end() || self.at_dedent()
        {
            let tok = &self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))];
            return Err(self.err(tok.span, "Unexpected end of block"));
        }
        if matches!(self.tokens[self.pos].kind, TokenKind::Indent)
        {
            return Err(self.err(self.tokens[self.pos].span, "Unexpected indentation"));
        }
        let mut idx = self.pos;
        while idx < self.tokens.len()
            && !matches!(self.tokens[idx].kind, TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof)
        {
            if matches!(self.tokens[idx].kind, TokenKind::Indent)
            {
                return Err(self.err(self.tokens[idx].span, "Unexpected indent"));
            }
            idx += 1;
        }
        Ok(idx)
    }

    pub fn peek_line(&self) -> Result<&'a [Token], Vec<Diagnostic>> { Ok(&self.tokens[self.pos..self.scan_line_end()?]) }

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
        while !self.at_end() { body.extend(self.parse_stmts()?); }
        Ok(ModuleNode { body })
    }

    pub fn parse_suite(&mut self, inline: &[Token]) -> Result<Vec<Stmt>, Vec<Diagnostic>>
    {
        let span = inline.first().or_else(|| self.tokens.get(self.pos)).map_or(Span::point(1, 1), |t| t.span);
        self.enter_depth(span)?;
        if !inline.is_empty()
        {
            let res = parse_simple_stmts(self, inline);
            self.exit_depth();
            return res;
        }
        if let Err(e) = self.expect_indent() { self.exit_depth(); return Err(e); }
        let mut stmts = Vec::new();
        while !self.consume_dedent()
        {
            match self.parse_stmts()
            {
                Ok(ss) => stmts.extend(ss),
                Err(e) => { self.exit_depth(); return Err(e); }
            }
        }
        self.exit_depth();
        Ok(stmts)
    }

    pub fn parse_stmts(&mut self) -> Result<Vec<Stmt>, Vec<Diagnostic>>
    {
        if !self.at_end() && !self.at_dedent() && self.peek_lexeme() == "@"
        {
            return self.parse_decorated_stmt().map(|s| vec![s]);
        }
        let line_toks = self.read_logical_line()?.to_vec();
        let span = line_toks[0].span;
        match line_toks[0].lexeme.as_str()
        {
            "if" => parse_if(self, &line_toks, span).map(|s| vec![s]),
            "while" => parse_while(self, &line_toks, span).map(|s| vec![s]),
            "for" => parse_for(self, &line_toks, false, span).map(|s| vec![s]),
            "try" => parse_try(self, &line_toks, span).map(|s| vec![s]),
            "with" => parse_with(self, &line_toks, false, span).map(|s| vec![s]),
            "def" => parse_func_def(self, &line_toks, Vec::new(), false, span).map(|s| vec![s]),
            "class" => parse_class_def(self, &line_toks, Vec::new(), span).map(|s| vec![s]),
            _ => self.parse_other_stmts(&line_toks, Vec::new()),
        }
    }

    fn parse_decorated_stmt(&mut self) -> Result<Stmt, Vec<Diagnostic>>
    {
        let mut decorators: Vec<Expr> = Vec::new();
        while !self.at_end() && !self.at_dedent() && self.peek_lexeme() == "@"
        {
            let dec_toks = self.read_logical_line()?.to_vec();
            if dec_toks.len() < 2 { return Err(self.err(dec_toks[0].span, "Empty decorator")); }
            decorators.push(parse_expr(&dec_toks[1..], self.filename, &mut self.next_id)?);
        }
        let line_toks = self.read_logical_line()?.to_vec();
        Ok(self.parse_other_stmts(&line_toks, decorators)?.into_iter().next().unwrap())
    }

    fn parse_other_stmts(&mut self, line_toks: &[Token], decorators: Vec<Expr>) -> Result<Vec<Stmt>, Vec<Diagnostic>>
    {
        let (vis, mod_toks) = split_visibility(line_toks);
        let is_priv = vis == Some("private");
        let span = line_toks[0].span;
        let kw = mod_toks[0].lexeme.as_str();
        if kw == "async" && mod_toks.get(1).is_some_and(|t| t.lexeme == "def")
        {
            return Ok(vec![with_private(parse_func_def(self, &mod_toks[1..], decorators, true, span)?, is_priv)]);
        }
        if vis.is_none() && decorators.is_empty() && kw == "async"
        {
            if mod_toks.get(1).is_some_and(|t| t.lexeme == "with") { return parse_with(self, &mod_toks[1..], true, span).map(|s| vec![s]); }
            if mod_toks.get(1).is_some_and(|t| t.lexeme == "for") { return parse_for(self, &mod_toks[1..], true, span).map(|s| vec![s]); }
        }
        if kw == "def" { return Ok(vec![with_private(parse_func_def(self, mod_toks, decorators, false, span)?, is_priv)]); }
        if kw == "class" { return Ok(vec![with_private(parse_class_def(self, mod_toks, decorators, span)?, is_priv)]); }
        if !decorators.is_empty() { return Err(self.err(span, "Decorators only apply to def or class")); }
        if kw == "interface" && mod_toks.get(1).is_some_and(|t| matches!(t.kind, TokenKind::Ident(_)))
        {
            return Ok(vec![with_private(parse_interface(self, mod_toks, span)?, is_priv)]);
        }
        if vis.is_none()
        {
            if is_match_header(line_toks) { return parse_match(self, line_toks, span).map(|s| vec![s]); }
            if matches!(kw, "elif" | "else" | "except" | "finally") { return Err(self.err(span, format!("Unexpected '{kw}' without matching header"))); }
        }
        parse_simple_stmts(self, line_toks)
    }
}
