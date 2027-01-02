//! Lexer tokens, source spans, and token-slice utilities for Tython.

/// 1-based source span covering start and end positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span
{
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

impl Span
{
    /// Construct a span from explicit 1-based start and end coordinates.
    pub fn new(line: usize, col: usize, end_line: usize, end_col: usize) -> Self
    {
        Self { line, col, end_line, end_col }
    }

    /// Construct a single-point span at 1-based `(line, col)`.
    pub fn point(line: usize, col: usize) -> Self
    {
        Self { line, col, end_line: line, end_col: col }
    }

    /// Combine start of `self` with end of `other`.
    pub fn to(self, other: Span) -> Self
    {
        Self
        {
            line: self.line,
            col: self.col,
            end_line: other.end_line,
            end_col: other.end_col,
        }
    }
}

/// Lexical token kinds emitted by the Tython lexer.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind
{
    Ident(String),
    Int(String),
    Float(f64),
    Complex(f64),
    Str
    {
        value: String,
        is_fstring: bool,
        raw: bool,
    },
    RawPyStr(String),
    Bytes(String),
    Op(String),
    Newline,
    Indent,
    Dedent,
    Eof,
}

/// Single token paired with its raw lexeme and 1-based source span.
#[derive(Debug, Clone, PartialEq)]
pub struct Token
{
    pub kind: TokenKind,
    pub lexeme: String,
    pub span: Span,
}

impl Token
{
    /// Return true if this token is an operator matching `op`.
    pub fn is_op(&self, op: &str) -> bool
    {
        matches!(&self.kind, TokenKind::Op(s) if s == op)
    }

    /// Return true if this token is an identifier matching `name`.
    pub fn is_ident(&self, name: &str) -> bool
    {
        matches!(&self.kind, TokenKind::Ident(s) if s == name)
    }

    /// Return true if this token is an identifier and not a Python hard keyword.
    pub fn is_valid_ident(&self) -> bool
    {
        matches!(&self.kind, TokenKind::Ident(s) if !is_hard_keyword(s))
    }

    /// Return the identifier name if this token is `TokenKind::Ident`.
    pub fn as_ident(&self) -> Option<&str>
    {
        match &self.kind
        {
            TokenKind::Ident(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Return true if `s` is a Python 3.12 hard keyword.
pub fn is_hard_keyword(s: &str) -> bool
{
    const KWS: &[&str] = &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "try", "while", "with", "yield",
    ];
    KWS.contains(&s)
}

/// Find first index `>= start` at bracket depth 0 whose lexeme is in `ops`.
pub fn find_top_level_op(tokens: &[Token], ops: &[&str], start: usize) -> Option<usize>
{
    let mut depth: usize = 0;
    for (idx, tok) in tokens.iter().enumerate().skip(start)
    {
        match tok.lexeme.as_str()
        {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            s if depth == 0 && ops.contains(&s) => return Some(idx),
            _ => {}
        }
    }
    None
}

/// Return the index of the closing bracket matching `tokens[open_idx]`, if any.
pub fn find_matching_bracket(tokens: &[Token], open_idx: usize) -> Option<usize>
{
    let mut depth: usize = 0;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx)
    {
        match tok.lexeme.as_str()
        {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" =>
            {
                depth = depth.saturating_sub(1);
                if depth == 0 { return Some(idx); }
            }
            _ => {}
        }
    }
    None
}

/// Split `tokens` at bracket depth 0 wherever `lexeme == sep`.
pub fn split_top_level<'a>(tokens: &'a [Token], sep: &str) -> Vec<&'a [Token]>
{
    let mut groups: Vec<&'a [Token]> = Vec::new();
    let mut start = 0;
    let mut depth: usize = 0;
    for (idx, tok) in tokens.iter().enumerate()
    {
        match tok.lexeme.as_str()
        {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            s if depth == 0 && s == sep =>
            {
                groups.push(&tokens[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    groups.push(&tokens[start..]);
    groups
}
