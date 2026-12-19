//! Full `lambda` parameter list parser preserving kinds, defaults, and parameter order.

use crate::diagnostics::Diagnostic;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, ExprKind, ParamKind, ParamNode};
use crate::syntax::expr_parser::parse_single_expr;
use crate::syntax::token::Span;

/// Parse `lambda [params]: body`, validating `/`, `*`, `*args`, `**kwargs`, and default ordering.
pub(super) fn parse_lambda(c: &mut TokCursor<'_>, start: Span) -> Result<Expr, Vec<Diagnostic>>
{
    let mut g = c.guard_depth(start)?;
    let c = &mut *g;
    let mut params: Vec<ParamNode> = Vec::new();
    let mut saw_star = false;
    let mut saw_kwargs = false;
    let mut seen_pos_default = false;

    if !c.match_op(":")
    {
        loop
        {
            if c.peek()?.is_op(":") { break; }
            if c.match_op("/")
            {
                if params.is_empty() || saw_star || saw_kwargs
                {
                    return Err(vec![c.err(&c.tokens[c.pos - 1], "Invalid '/' placement in lambda")]);
                }
                for p in &mut params { if p.kind == ParamKind::PosOrKw { p.kind = ParamKind::PosOnly; } }
            }
            else if c.match_op("**")
            {
                if saw_kwargs { return Err(vec![c.err(&c.tokens[c.pos - 1], "Duplicate '**' in lambda")]); }
                saw_kwargs = true;
                let (name, span) = take_param_name(c)?;
                let id = c.alloc();
                params.push(ParamNode { id, name, kind: ParamKind::KwArgs, type_ann: None, default: None, span });
            }
            else if c.match_op("*")
            {
                if saw_star || saw_kwargs { return Err(vec![c.err(&c.tokens[c.pos - 1], "Invalid '*' in lambda")]); }
                saw_star = true;
                if c.peek()?.is_valid_ident()
                {
                    let (name, span) = take_param_name(c)?;
                    let id = c.alloc();
                    params.push(ParamNode { id, name, kind: ParamKind::VarArgs, type_ann: None, default: None, span });
                }
            }
            else
            {
                if saw_kwargs { return Err(vec![c.err(c.peek()?, "Parameter follows **kwargs in lambda")]); }
                let (name, p_span) = take_param_name(c)?;
                let default = if c.match_op("=") { Some(parse_single_expr(c)?) } else { None };
                let kind = if saw_star { ParamKind::KwOnly } else { ParamKind::PosOrKw };
                if kind == ParamKind::PosOrKw
                {
                    if default.is_some() { seen_pos_default = true; }
                    else if seen_pos_default
                    {
                        return Err(vec![c.err(&c.tokens[c.pos - 1], "Non-default parameter follows default parameter")]);
                    }
                }
                let span = default.as_ref().map_or(p_span, |d| p_span.to(d.span));
                let id = c.alloc();
                params.push(ParamNode { id, name, kind, type_ann: None, default, span });
            }
            if !c.match_op(",") { break; }
        }
        c.expect_op(":")?;
    }
    let body = Box::new(parse_single_expr(c)?);
    let span = start.to(body.span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Lambda { params, body } })
}

fn take_param_name(c: &mut TokCursor<'_>) -> Result<(String, Span), Vec<Diagnostic>>
{
    let tok = c.peek()?;
    if !tok.is_valid_ident() { return Err(vec![c.err(tok, "Expected lambda parameter name")]); }
    let t = c.advance()?;
    Ok((t.lexeme.clone(), t.span))
}
