//! Syntax analysis (lexer, AST, type parser, expression parser, statement parser).

mod _ast_drop;
mod _class_parser;
mod _ctrl_parser;
mod _decl_parser;
mod _expr_atom;
mod _expr_coll;
mod _expr_logic;
mod _expr_ops;
mod _expr_postfix;
mod _fstring;
mod _fstring_scan;
mod _func_parser;
mod _import_parser;
mod _lambda_parser;
mod _lex_esc;
mod _lex_lit;
mod _lex_str;
mod _match_parser;
mod _pat_atom;
mod _pattern_ast;
mod _simple_stmt;
mod _stmt_ast;
mod _stmt_drop;
mod _stmt_extra;
mod _tok_cursor;
mod _try_parser;
mod _type_ast;
mod _type_param_parser;
mod _type_sub;
mod _unicode_name;
mod _var_parser;
mod _vis_decl;
mod _with_parser;
mod _xid_ident;
pub mod ast;
pub mod expr_parser;
pub mod lexer;
pub mod pattern_parser;
pub mod pyi_recover;
pub mod stmt_parser;
pub mod token;
pub mod type_parser;
pub use _type_param_parser::TypeParamSpec;

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{ModuleNode, TypeNode};
use crate::syntax::lexer::tokenize;
use crate::syntax::stmt_parser::Parser;

/// Parse a Tython `.typy` source string into a `ModuleNode` AST.
pub fn parse_source(source: &str, filename: &str) -> Result<ModuleNode, Vec<Diagnostic>>
{
    let tokens = tokenize(source, filename)?;
    Parser::new(&tokens, filename).parse_module()
}

/// Parse a standalone Tython type annotation string into a `TypeNode`.
pub fn parse_type_str(src: &str, filename: &str) -> Result<TypeNode, Vec<Diagnostic>>
{
    type_parser::parse_type_str(src, filename)
}
