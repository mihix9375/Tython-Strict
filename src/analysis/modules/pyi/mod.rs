//! Parser and static symbol extractor for Python `.pyi` stub files (`#288`, `#290`, `#294`).

pub(crate) mod class;
pub(crate) mod cond;
pub(crate) mod dataclass_pyi;
pub(crate) mod reexport;
pub(crate) mod types;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::analysis::decls::decl_bind::make_class_def_id;
use crate::analysis::decls::overload_bind::is_overload_dec;
use crate::analysis::modules::loader::ModuleLoader;
use crate::analysis::modules::pyi::class::{resolve_pyi_class, resolve_pyi_func};
use crate::analysis::modules::pyi::cond::{expand_pyi_items, PyiItem};
use crate::analysis::modules::pyi::dataclass_pyi::merge_pyi_branches;
use crate::analysis::modules::pyi::reexport::collect_pyi_imports_with_loader;
use crate::analysis::modules::pyi::types::{expr_chain, resolve_pyi_expr, resolve_pyi_type_node, strip_typing_prefix, type_node_base_name};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, TypeNode};
use crate::syntax::pyi_recover::parse_pyi_tolerant;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{FieldSpec, FuncType, TType, TypedDictShape};

pub fn load_pyi_symbols(path: &Path) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>) { load_pyi_symbols_with_loader(path, &mut ModuleLoader::default()) }
pub(crate) fn load_pyi_symbols_with_loader(path: &Path, loader: &mut ModuleLoader) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>) { load_pyi_inner_with_loader(path, &mut HashSet::new(), loader) }
pub(super) fn load_pyi_inner_with_loader(path: &Path, seen: &mut HashSet<PathBuf>, loader: &mut ModuleLoader) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    let filename = path.to_string_lossy().into_owned();
    let Ok(src) = std::fs::read_to_string(path) else { return (HashMap::new(), HashMap::new(), vec![Diagnostic::error(&filename, 1, 1, "TY001", "Failed to read .pyi stub file")]); };
    parse_pyi_str_inner(&src, &filename, Some(path), seen, loader)
}
pub fn parse_pyi_str(source: &str, filename: &str) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>) { parse_pyi_str_inner(source, filename, None, &mut HashSet::new(), &mut ModuleLoader::default()) }
fn collect_flat<'a>(items: &[PyiItem<'a>], out: &mut Vec<&'a Stmt>) { for it in items { match it { PyiItem::Single(s) => out.push(s), PyiItem::Either(a, b) => { collect_flat(a, out); collect_flat(b, out); } } } }

fn parse_pyi_str_inner(source: &str, filename: &str, stub_path: Option<&Path>, seen: &mut HashSet<PathBuf>, loader: &mut ModuleLoader) -> (HashMap<String, Symbol>, TypeEnv, Vec<Diagnostic>)
{
    let (module, _) = parse_pyi_tolerant(source, filename);
    let items = expand_pyi_items(&module.body);
    let mut flat = Vec::new();
    collect_flat(&items, &mut flat);
    let (mut symbols, mut type_env, mut known_tv) = (HashMap::new(), TypeEnv::new(), BTreeSet::new());
    let mut tv_bounds: HashMap<String, (Vec<TType>, bool)> = HashMap::new();
    let flat_owned: Vec<Stmt> = flat.iter().map(|s| (*s).clone()).collect();
    collect_pyi_imports_with_loader(&flat_owned, stub_path, filename, &mut symbols, &mut type_env, seen, loader);
    for stmt in &flat
    {
        match &stmt.kind
        {
            StmtKind::ClassDef { name, .. } =>
            {
                let did = make_class_def_id(filename, stmt.span, name);
                type_env.insert(name.clone(), TType::TypeRef(did.clone()));
                type_env.insert(did.clone(), TType::TypeRef(did));
            }
            StmtKind::TypeAlias { name, .. } => { type_env.insert(name.clone(), TType::TypeRef(name.clone())); }
            StmtKind::VarDecl { name, type_ann: Some(ann), .. } if type_node_base_name(ann) == "TypeAlias" => { type_env.insert(name.clone(), TType::TypeRef(name.clone())); }
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(t_name), .. }, value, op: None } =>
            {
                if let ExprKind::Call { func, .. } = &value.kind
                {
                    let stripped = strip_typing_prefix(&expr_chain(func).unwrap_or_default()).to_string();
                    if stripped == "TypeVar"
                    {
                        known_tv.insert(t_name.clone());
                        if let Some(ltv) = crate::analysis::decls::namedtuple::try_parse_legacy_tv(t_name, value, &type_env, &mut Vec::new(), filename)
                        {
                            if !ltv.constraints.is_empty() { tv_bounds.insert(t_name.clone(), (ltv.constraints, true)); }
                            else if let Some(b) = ltv.bound { tv_bounds.insert(t_name.clone(), (vec![b], false)); }
                        }
                    }
                    else if stripped == "ParamSpec" { type_env.insert(t_name.clone(), TType::TypeVar { name: format!("__ps::{t_name}"), bound: None }); }
                    else if stripped == "TypedDict" { type_env.insert(t_name.clone(), TType::TypeRef(t_name.clone())); }
                }
                else if is_alias_rhs_expr(value) { type_env.entry(t_name.clone()).or_insert_with(|| TType::TypeRef(t_name.clone())); }
            }
            _ => {}
        }
    }
    let mut ov_map: HashMap<String, Vec<FuncType>> = HashMap::new();
    process_pyi_items(&items, &mut symbols, &mut type_env, &known_tv, &tv_bounds, &mut ov_map, filename);
    let mod_uid = crate::analysis::module_loader::real_file_path(Some(filename)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| filename.to_string());
    let mut sym_tys: Vec<&mut TType> = symbols.values_mut().map(|s| &mut s.ty).collect();
    crate::types::unfold::qualify_exports(&mut sym_tys, &mut type_env, &mod_uid);
    (symbols, type_env, Vec::new())
}

#[allow(clippy::too_many_arguments)]
fn process_pyi_items(items: &[PyiItem<'_>], symbols: &mut HashMap<String, Symbol>, type_env: &mut TypeEnv, known_tv: &BTreeSet<String>, tv_bounds: &HashMap<String, (Vec<TType>, bool)>, ov_map: &mut HashMap<String, Vec<FuncType>>, filename: &str)
{
    let empty_tp = BTreeSet::new();
    for item in items
    {
        match item
        {
            PyiItem::Either(a, b) =>
            {
                let (mut sa, mut ea, mut oa) = (HashMap::new(), type_env.clone(), HashMap::new());
                let (mut sb, mut eb, mut ob) = (HashMap::new(), type_env.clone(), HashMap::new());
                process_pyi_items(a, &mut sa, &mut ea, known_tv, tv_bounds, &mut oa, filename);
                process_pyi_items(b, &mut sb, &mut eb, known_tv, tv_bounds, &mut ob, filename);
                merge_pyi_branches(symbols, type_env, sa, ea, sb, eb);
            }
            PyiItem::Single(stmt) =>
            {
                let (line, col) = (stmt.span.line, stmt.span.col);
                match &stmt.kind
                {
                    StmtKind::TypeAlias { name, type_params, value, .. } =>
                    {
                        let mut tp = known_tv.clone(); tp.extend(type_params.iter().cloned());
                        let ty = resolve_pyi_type_node(value, type_env, &tp, None);
                        type_env.insert(name.clone(), ty.clone());
                        symbols.insert(name.clone(), Symbol::new(name, ty, SymbolKind::TypeAlias, line, col, false));
                    }
                    StmtKind::Assign { target: Expr { kind: ExprKind::Name(t_name), .. }, value, op: None } =>
                    {
                        if let Some(td_ty) = try_functional_typed_dict(t_name, value, type_env, known_tv) { type_env.insert(t_name.clone(), td_ty.clone()); symbols.insert(t_name.clone(), Symbol::new(t_name, td_ty, SymbolKind::TypeAlias, line, col, false)); }
                        else if let Some(nt) = crate::analysis::decls::namedtuple::try_parse_newtype(t_name, value, stmt.span, type_env, &mut Vec::new(), filename)
                        {
                            let ct = TType::Class(nt.clone());
                            type_env.insert(nt.def_id, ct.clone()); type_env.insert(t_name.clone(), ct.clone());
                            symbols.insert(t_name.clone(), Symbol::new(t_name, TType::Type(Box::new(ct)), SymbolKind::Class, line, col, false));
                        }
                        else if is_alias_rhs_expr(value)
                        {
                            let ty = resolve_pyi_expr(value, type_env, known_tv, None);
                            if !matches!(ty, TType::Unknown) || matches!(&value.kind, ExprKind::Name(n) if n == "Any" || n == "object") { type_env.insert(t_name.clone(), ty.clone()); symbols.insert(t_name.clone(), Symbol::new(t_name, ty, SymbolKind::TypeAlias, line, col, false)); }
                        }
                        else if let Some(ct) = literal_const_type(value) { symbols.insert(t_name.clone(), Symbol::new(t_name, ct, SymbolKind::Const, line, col, false)); }
                    }
                    StmtKind::VarDecl { name, type_ann: Some(ann), value, .. } => bind_ann_var(name, ann, value.as_ref(), line, col, type_env, symbols, known_tv),
                    StmtKind::FuncDef { name, type_params, params, ret, decorators, is_async, .. } =>
                    {
                        let fn_t = resolve_pyi_func(name, type_params, params, ret.as_ref(), *is_async, false, false, type_env, known_tv, &empty_tp, tv_bounds, None);
                        if is_overload_dec(decorators) { let entry = ov_map.entry(name.clone()).or_default(); entry.push(fn_t.clone()); let mut shell = fn_t; shell.overloads = entry.clone(); symbols.insert(name.clone(), Symbol::new(name, TType::Func(shell), SymbolKind::Func, line, col, false)); }
                        else if !ov_map.contains_key(name) { symbols.insert(name.clone(), Symbol::new(name, TType::Func(fn_t), SymbolKind::Func, line, col, false)); }
                    }
                    StmtKind::ClassDef { name, type_params, bases, fields, methods, body, decorators, .. } =>
                    {
                        let (cls_t, kind) = resolve_pyi_class(name, type_params, bases, fields, methods, body, decorators, type_env, known_tv, tv_bounds, filename, stmt.span);
                        if let TType::Class(ref c) = cls_t { type_env.insert(c.def_id.clone(), cls_t.clone()); }
                        type_env.insert(name.clone(), cls_t.clone());
                        let sym_t = if kind == SymbolKind::Class { TType::Type(Box::new(cls_t)) } else { cls_t };
                        symbols.insert(name.clone(), Symbol::new(name, sym_t, kind, line, col, false));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn is_alias_rhs_expr(expr: &Expr) -> bool { matches!(&expr.kind, ExprKind::Name(_) | ExprKind::Attribute { .. } | ExprKind::Subscript { .. } | ExprKind::Binary { op: crate::syntax::ast::BinOp::BitOr, .. }) }
fn literal_const_type(expr: &Expr) -> Option<TType>
{
    match &expr.kind
    {
        ExprKind::Bool(_) => Some(TType::bool()), ExprKind::Int(_) => Some(TType::int()), ExprKind::Float(_) => Some(TType::float()), ExprKind::Complex(_) => Some(TType::complex()),
        ExprKind::Str(_) | ExprKind::RawPyStr(_) => Some(TType::str()), ExprKind::Bytes(_) => Some(TType::bytes()), ExprKind::NoneLit => Some(TType::none()),
        ExprKind::Unary { operand, .. } => literal_const_type(operand), _ => None,
    }
}
fn try_functional_typed_dict(name: &str, value: &Expr, type_env: &TypeEnv, known_tv: &BTreeSet<String>) -> Option<TType>
{
    let ExprKind::Call { func, args, keywords } = &value.kind else { return None; };
    if strip_typing_prefix(&expr_chain(func)?) != "TypedDict" || args.len() < 2 { return None; }
    let ExprKind::Dict(entries) = &args[1].kind else { return None; };
    let total = !keywords.iter().any(|(k, v)| k.as_deref() == Some("total") && matches!(&v.kind, ExprKind::Bool(false)));
    let mut fields = Vec::new();
    for (k_opt, val_expr) in entries { if let Some(Expr { kind: ExprKind::Str(key_s), .. }) = k_opt { fields.push(FieldSpec::new(key_s.clone(), resolve_pyi_expr(val_expr, type_env, known_tv, None), total, false)); } }
    Some(TType::TypedDict(TypedDictShape { name: Some(name.to_string()), fields }))
}
#[allow(clippy::too_many_arguments)]
fn bind_ann_var(name: &str, ann: &TypeNode, value: Option<&Expr>, line: usize, col: usize, type_env: &mut TypeEnv, symbols: &mut HashMap<String, Symbol>, known_tv: &BTreeSet<String>)
{
    let base = type_node_base_name(ann);
    if base == "TypeAlias" { if let Some(val_expr) = value { let ty = resolve_pyi_expr(val_expr, type_env, known_tv, None); type_env.insert(name.to_string(), ty.clone()); symbols.insert(name.to_string(), Symbol::new(name, ty, SymbolKind::TypeAlias, line, col, false)); return; } }
    if base == "Final" && matches!(ann, TypeNode::Named { args, .. } if args.is_empty())
    { let ty = value.and_then(|v| literal_const_type(v).or_else(|| { let t = resolve_pyi_expr(v, type_env, known_tv, None); (!matches!(t, TType::Unknown)).then_some(t) })).unwrap_or(TType::Unknown); symbols.insert(name.to_string(), Symbol::new(name, ty, SymbolKind::Const, line, col, false)); return; }
    let ty = resolve_pyi_type_node(ann, type_env, known_tv, None);
    let kind = if base == "Final" { SymbolKind::Const } else { SymbolKind::Let };
    symbols.insert(name.to_string(), Symbol::new(name, ty, kind, line, col, false));
}
