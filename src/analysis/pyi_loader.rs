//! Parser and static symbol extractor for Python `.pyi` stub files.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use crate::analysis::_pyi_class::{resolve_pyi_class, resolve_pyi_func};
use crate::analysis::_pyi_types::{
    expr_chain, resolve_pyi_expr, resolve_pyi_type_node, strip_typing_prefix, type_node_base_name,
};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, StmtKind, TypeNode};
use crate::syntax::parse_source;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::TType;

/// Parse a `.pyi` stub file on disk into exported symbols, `TypeEnv`, and diagnostics.
pub fn load_pyi_symbols(path: &Path) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    let filename = path.to_string_lossy().into_owned();
    let Ok(src) = std::fs::read_to_string(path)
    else
    {
        let diag = Diagnostic::error(&filename, 1, 1, "TY001", "Failed to read .pyi stub file");
        return (HashMap::new(), HashMap::new(), vec![diag]);
    };
    parse_pyi_str(&src, &filename)
}

/// Parse a `.pyi` stub source string into exported symbols, `TypeEnv`, and diagnostics.
pub fn parse_pyi_str(source: &str, filename: &str) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    let module = match parse_source(source, filename)
    {
        Ok(m) => m,
        Err(diags) => return (HashMap::new(), HashMap::new(), diags),
    };
    let mut symbols: HashMap<String, Symbol> = HashMap::new();
    let mut type_env: TypeEnv = HashMap::new();
    let mut known_tv: BTreeSet<String> = BTreeSet::new();

    for stmt in &module.body
    {
        match &stmt.kind
        {
            StmtKind::ClassDef { name, .. } | StmtKind::TypeAlias { name, .. } =>
            {
                type_env.insert(name.clone(), TType::TypeRef(name.clone()));
            }
            StmtKind::VarDecl { name, type_ann: Some(ann), .. }
                if type_node_base_name(ann) == "TypeAlias" =>
            {
                type_env.insert(name.clone(), TType::TypeRef(name.clone()));
            }
            StmtKind::Assign { target, value, op: None } =>
            {
                if let (ExprKind::Name(t_name), ExprKind::Call { func, .. }) =
                    (&target.kind, &value.kind)
                {
                    let head = expr_chain(func).unwrap_or_default();
                    if strip_typing_prefix(&head) == "TypeVar" { known_tv.insert(t_name.clone()); }
                }
            }
            _ => {}
        }
    }

    for stmt in &module.body
    {
        let (line, col) = (stmt.span.line, stmt.span.col);
        match &stmt.kind
        {
            StmtKind::TypeAlias { name, type_params, value, .. } =>
            {
                let mut tp = known_tv.clone();
                tp.extend(type_params.iter().cloned());
                let ty = resolve_pyi_type_node(value, &type_env, &tp, None);
                type_env.insert(name.clone(), ty.clone());
                symbols.insert(name.clone(), Symbol::new(name, ty, SymbolKind::TypeAlias, line, col, false));
            }
            StmtKind::VarDecl { name, type_ann: Some(ann), value, .. } =>
            {
                bind_ann_var(name, ann, value.as_ref(), line, col, &mut type_env, &mut symbols, &known_tv);
            }
            StmtKind::FuncDef { name, type_params, params, ret, .. } =>
            {
                let fn_t = resolve_pyi_func(name, type_params, params, ret.as_ref(), &type_env, &known_tv, None);
                symbols.insert(name.clone(), Symbol::new(name, TType::Func(fn_t), SymbolKind::Func, line, col, false));
            }
            StmtKind::ClassDef { name, type_params, bases, fields, methods, body, .. } =>
            {
                let (cls_t, kind) =
                    resolve_pyi_class(name, type_params, bases, fields, methods, body, &type_env, &known_tv);
                type_env.insert(name.clone(), cls_t.clone());
                symbols.insert(name.clone(), Symbol::new(name, cls_t, kind, line, col, false));
            }
            _ => {}
        }
    }
    (symbols, type_env, Vec::new())
}

#[allow(clippy::too_many_arguments)]
fn bind_ann_var(
    name: &str,
    ann: &TypeNode,
    value: Option<&Expr>,
    line: usize,
    col: usize,
    type_env: &mut TypeEnv,
    symbols: &mut HashMap<String, Symbol>,
    known_tv: &BTreeSet<String>,
)
{
    let base = type_node_base_name(ann);
    if base == "TypeAlias"
    {
        if let Some(val_expr) = value
        {
            let ty = resolve_pyi_expr(val_expr, type_env, known_tv, None);
            type_env.insert(name.to_string(), ty.clone());
            symbols.insert(name.to_string(), Symbol::new(name, ty, SymbolKind::TypeAlias, line, col, false));
            return;
        }
    }
    let ty = resolve_pyi_type_node(ann, type_env, known_tv, None);
    let kind = if base == "Final" { SymbolKind::Const } else { SymbolKind::Let };
    symbols.insert(name.to_string(), Symbol::new(name, ty, kind, line, col, false));
}
