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
use crate::types::typesys::{FieldSpec, TType, TypedDictShape};

/// Parse a `.pyi` stub file on disk into exported symbols, `TypeEnv`, and diagnostics.
pub fn load_pyi_symbols(path: &Path) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    load_pyi_inner(path, &mut std::collections::HashSet::new())
}

pub(super) fn load_pyi_inner(path: &Path, seen: &mut std::collections::HashSet<std::path::PathBuf>) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    let filename = path.to_string_lossy().into_owned();
    let Ok(src) = std::fs::read_to_string(path)
    else
    {
        let diag = Diagnostic::error(&filename, 1, 1, "TY001", "Failed to read .pyi stub file");
        return (HashMap::new(), HashMap::new(), vec![diag]);
    };
    parse_pyi_str_inner(&src, &filename, Some(path), seen)
}

/// Parse a `.pyi` stub source string into exported symbols, `TypeEnv`, and diagnostics.
pub fn parse_pyi_str(source: &str, filename: &str) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    parse_pyi_str_inner(source, filename, None, &mut std::collections::HashSet::new())
}

fn parse_pyi_str_inner(source: &str, filename: &str, stub_path: Option<&Path>, seen: &mut std::collections::HashSet<std::path::PathBuf>) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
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
                if let (ExprKind::Name(t_name), ExprKind::Call { func, .. }) = (&target.kind, &value.kind)
                {
                    let head = expr_chain(func).unwrap_or_default();
                    let stripped = strip_typing_prefix(&head);
                    if stripped == "TypeVar" { known_tv.insert(t_name.clone()); }
                    else if stripped == "TypedDict" { type_env.insert(t_name.clone(), TType::TypeRef(t_name.clone())); }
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
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(t_name), .. }, value, op: None } =>
            {
                if let Some(td_ty) = try_functional_typed_dict(t_name, value, &type_env, &known_tv)
                {
                    type_env.insert(t_name.clone(), td_ty.clone());
                    symbols.insert(t_name.clone(), Symbol::new(t_name, td_ty, SymbolKind::TypeAlias, line, col, false));
                }
            }
            StmtKind::VarDecl { name, type_ann: Some(ann), value, .. } =>
            {
                bind_ann_var(name, ann, value.as_ref(), line, col, &mut type_env, &mut symbols, &known_tv);
            }
            StmtKind::FuncDef { name, type_params, params, ret, is_async, .. } =>
            {
                let fn_t = resolve_pyi_func(name, type_params, params, ret.as_ref(), *is_async, false, false, &type_env, &known_tv, None);
                symbols.insert(name.clone(), Symbol::new(name, TType::Func(fn_t), SymbolKind::Func, line, col, false));
            }
            StmtKind::ClassDef { name, type_params, bases, fields, methods, body, decorators, .. } =>
            {
                let (cls_t, kind) = resolve_pyi_class(name, type_params, bases, fields, methods, body, decorators, &type_env, &known_tv);
                type_env.insert(name.clone(), cls_t.clone());
                let sym_t = if kind == SymbolKind::Class { TType::Type(Box::new(cls_t)) } else { cls_t };
                symbols.insert(name.clone(), Symbol::new(name, sym_t, kind, line, col, false));
            }
            _ => {}
        }
    }
    crate::analysis::_pyi_reexport::collect_pyi_reexports(&module, stub_path, &mut symbols, &mut type_env, seen);
    (symbols, type_env, Vec::new())
}

fn try_functional_typed_dict(
    name: &str, value: &Expr, type_env: &TypeEnv, known_tv: &BTreeSet<String>,
) -> Option<TType>
{
    let ExprKind::Call { func, args, keywords } = &value.kind else { return None; };
    let head = expr_chain(func)?;
    if strip_typing_prefix(&head) != "TypedDict" || args.len() < 2 { return None; }
    let ExprKind::Dict(entries) = &args[1].kind else { return None; };
    let total = !keywords.iter().any(|(k, v)|
    {
        k.as_deref() == Some("total") && matches!(&v.kind, ExprKind::Bool(false))
    });
    let mut fields = Vec::new();
    for (k_opt, val_expr) in entries
    {
        let Some(Expr { kind: ExprKind::Str(key_s), .. }) = k_opt else { continue; };
        let ft = resolve_pyi_expr(val_expr, type_env, known_tv, None);
        fields.push(FieldSpec::new(key_s.clone(), ft, total, false));
    }
    Some(TType::TypedDict(TypedDictShape { name: Some(name.to_string()), fields }))
}

#[allow(clippy::too_many_arguments)]
fn bind_ann_var(
    name: &str, ann: &TypeNode, value: Option<&Expr>, line: usize, col: usize,
    type_env: &mut TypeEnv, symbols: &mut HashMap<String, Symbol>, known_tv: &BTreeSet<String>,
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
