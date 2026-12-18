//! Lexical symbol table, scope arena, and binding result types for Tython.

use std::collections::{BTreeSet, HashMap};

use crate::diagnostics::Diagnostic;
use crate::types::subtyping::TypeEnv;
use crate::types::TType;

/// Built-in `typing` module symbols recognized during type and import resolution.
pub const TYPING_SYMBOLS: &[&str] = &[
    "Any", "Callable", "ClassVar", "Dict", "Final", "Generic", "Literal",
    "Never", "NoReturn", "Optional", "Protocol", "Self", "Set", "Tuple",
    "Type", "TypedDict", "TypeVar", "Union", "List",
];

/// Return `true` if `name` is a known standard `typing` symbol.
pub fn is_typing_symbol(name: &str) -> bool
{
    TYPING_SYMBOLS.contains(&name)
}

/// Binding category of a symbol in a lexical scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolKind
{
    Const, Let, Param, Func, Class, Interface, TypeAlias, Import,
}

/// Bound variable, function, class, interface, type alias, or import symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol
{
    pub name: String,
    pub ty: TType,
    pub kind: SymbolKind,
    pub line: usize,
    pub col: usize,
    pub is_private: bool,
}

impl Symbol
{
    /// Construct a new `Symbol` entry.
    pub fn new(name: impl Into<String>, ty: TType, kind: SymbolKind, line: usize, col: usize, is_private: bool) -> Self
    {
        Self { name: name.into(), ty, kind, line, col, is_private }
    }
}

/// Arena identifier for a lexical `ScopeNode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScopeId(pub usize);

/// Single lexical scope node with an optional enclosing parent `ScopeId`.
#[derive(Debug, Clone, Default)]
pub struct ScopeNode
{
    pub parent: Option<ScopeId>,
    pub symbols: HashMap<String, Symbol>,
}

/// Flat arena of lexical scopes supporting parent-chain lookup and child creation.
#[derive(Debug, Clone)]
pub struct ScopeTable
{
    nodes: Vec<ScopeNode>,
}

impl ScopeTable
{
    /// Create a new `ScopeTable` containing an empty root scope at `ScopeId(0)`.
    pub fn new() -> Self
    {
        Self { nodes: vec![ScopeNode::default()] }
    }

    /// Return the root module scope identifier.
    pub fn root(&self) -> ScopeId
    {
        ScopeId(0)
    }

    /// Allocate a new child scope whose parent is `parent`.
    pub fn child(&mut self, parent: ScopeId) -> ScopeId
    {
        let id = ScopeId(self.nodes.len());
        self.nodes.push(ScopeNode { parent: Some(parent), symbols: HashMap::new() });
        id
    }

    /// Register `sym` in `scope`; return `false` if already defined locally.
    pub fn define(&mut self, scope: ScopeId, sym: Symbol) -> bool
    {
        let Some(node) = self.nodes.get_mut(scope.0) else { return false; };
        if node.symbols.contains_key(&sym.name) { return false; }
        node.symbols.insert(sym.name.clone(), sym);
        true
    }

    /// Insert or overwrite `sym` in `scope`.
    pub fn redefine(&mut self, scope: ScopeId, sym: Symbol)
    {
        if let Some(node) = self.nodes.get_mut(scope.0) { node.symbols.insert(sym.name.clone(), sym); }
    }

    /// Return the enclosing parent `ScopeId` of `scope`, if any.
    pub fn parent(&self, scope: ScopeId) -> Option<ScopeId>
    {
        self.nodes.get(scope.0)?.parent
    }

    /// Look up `name` in `scope` or any enclosing ancestor scope.
    pub fn lookup(&self, scope: ScopeId, name: &str) -> Option<&Symbol>
    {
        let mut cur = Some(scope);
        while let Some(id) = cur
        {
            let node = self.nodes.get(id.0)?;
            if let Some(sym) = node.symbols.get(name) { return Some(sym); }
            cur = node.parent;
        }
        None
    }

    /// Look up `name` walking from `scope` up to and including `fn_scope`, stopping there.
    /// Returns `None` if `scope` is not inside `fn_scope`.
    pub fn lookup_since(&self, scope: ScopeId, fn_scope: ScopeId, name: &str) -> Option<&Symbol>
    {
        let mut cur = Some(scope);
        let mut found: Option<&Symbol> = None;
        while let Some(id) = cur
        {
            let node = self.nodes.get(id.0)?;
            if found.is_none() { found = node.symbols.get(name); }
            if id == fn_scope { return found; }
            cur = node.parent;
        }
        None
    }

    /// Look up `name` strictly below `stop_at` starting from `scope` (excluding `stop_at`).
    pub fn lookup_below(&self, scope: ScopeId, stop_at: ScopeId, name: &str) -> Option<&Symbol>
    {
        let mut cur = Some(scope);
        while let Some(id) = cur
        {
            if id == stop_at { return None; }
            let node = self.nodes.get(id.0)?;
            if let Some(sym) = node.symbols.get(name) { return Some(sym); }
            cur = node.parent;
        }
        None
    }

    /// Look up `name` only in `scope` without walking parent scopes.
    pub fn lookup_local(&self, scope: ScopeId, name: &str) -> Option<&Symbol>
    {
        self.nodes.get(scope.0)?.symbols.get(name)
    }

    /// Return a reference to the local symbol map of `scope`.
    pub fn symbols(&self, scope: ScopeId) -> Option<&HashMap<String, Symbol>>
    {
        Some(&self.nodes.get(scope.0)?.symbols)
    }
}

/// Output of binding top-level module declarations.
#[derive(Debug, Clone)]
pub struct BindResult
{
    pub scopes: ScopeTable,
    pub root_scope: ScopeId,
    pub type_env: TypeEnv,
    pub private_names: BTreeSet<String>,
    pub diagnostics: Vec<Diagnostic>,
}
