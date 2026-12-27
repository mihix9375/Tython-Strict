//! Transitive propagation of `orderable_tps` across top-level generic functions using `ast_walk` (`#235`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::ast_walk::{for_each_expr_child, for_each_stmt_block, for_each_stmt_expr};
use crate::analysis::constraints::orderable_infer::collect_type_node_tps;
use crate::analysis::scope::{ScopeId, ScopeTable, Symbol, SymbolKind};
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, ParamNode, Stmt, StmtKind};
use crate::types::typesys::TType;

type FnMap<'a> = HashMap<String, (&'a [ParamNode], &'a [Stmt], &'a [String])>;
type ParamTpMap = HashMap<String, Vec<BTreeSet<String>>>;

/// Propagate `orderable_tps` transitively across top-level generic functions (`#235`).
pub(crate) fn propagate_orderable_tps(module: &ModuleNode, scopes: &mut ScopeTable, root: ScopeId)
{
    let mut funcs: FnMap<'_> = HashMap::new();
    let mut ord_map: HashMap<String, BTreeSet<String>> = HashMap::new();
    for s in &module.body
    {
        if let StmtKind::FuncDef { name, type_params, params, body, .. } = &s.kind
        {
            if type_params.is_empty() { continue; }
            funcs.insert(name.clone(), (params, body, type_params));
            if let Some(sym) = scopes.lookup_local(root, name)
            {
                if let TType::Func(f) = &sym.ty { ord_map.insert(name.clone(), f.orderable_tps.iter().cloned().collect()); }
            }
        }
    }
    let fn_params: ParamTpMap = funcs.iter().map(|(n, (ps, _, tps))|
    {
        let tp_set: BTreeSet<String> = tps.iter().cloned().collect();
        let pv = ps.iter().map(|p|
        {
            let mut u = BTreeSet::new();
            if let Some(a) = &p.type_ann { collect_type_node_tps(a, &tp_set, &mut u); }
            u
        }).collect();
        (n.clone(), pv)
    }).collect();
    for _ in 0..8
    {
        let mut changed = false;
        for (name, (ps, body, tps)) in &funcs
        {
            let tp_set: BTreeSet<String> = tps.iter().cloned().collect();
            let mut vmap: HashMap<String, BTreeSet<String>> = HashMap::new();
            for p in *ps
            {
                if let Some(a) = &p.type_ann
                {
                    let mut u = BTreeSet::new();
                    collect_type_node_tps(a, &tp_set, &mut u);
                    if !u.is_empty() { vmap.insert(p.name.clone(), u); }
                }
            }
            let mut added = BTreeSet::new();
            scan_call_tps(body, &mut vmap, &funcs, &fn_params, &ord_map, &mut added);
            if let Some(cur) = ord_map.get_mut(name)
            {
                let before = cur.len();
                cur.extend(added);
                if cur.len() != before { changed = true; }
            }
        }
        if !changed { break; }
    }
    for (name, (_, _, tps)) in &funcs
    {
        let Some(set) = ord_map.get(name) else { continue; };
        let Some(sym) = scopes.lookup_local(root, name).cloned() else { continue; };
        if let TType::Func(mut f) = sym.ty
        {
            let next: Vec<String> = tps.iter().filter(|tp| set.contains(*tp)).cloned().collect();
            if next != f.orderable_tps
            {
                f.orderable_tps = next;
                scopes.redefine(root, Symbol::new(name, TType::Func(f), SymbolKind::Func, sym.line, sym.col, sym.is_private));
            }
        }
    }
}

fn scan_call_tps(
    stmts: &[Stmt], vmap: &mut HashMap<String, BTreeSet<String>>,
    funcs: &FnMap<'_>, fn_params: &ParamTpMap,
    ord_map: &HashMap<String, BTreeSet<String>>, out: &mut BTreeSet<String>,
)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { name, value: Some(v), .. } =>
            {
                scan_expr_call_tps(v, vmap, funcs, fn_params, ord_map, out);
                if let ExprKind::Name(src) = &v.kind { if let Some(ts) = vmap.get(src).cloned() { vmap.insert(name.clone(), ts); } }
            }
            StmtKind::FuncDef { .. } | StmtKind::ClassDef { .. } => {}
            _ =>
            {
                for_each_stmt_expr(s, &mut |e| scan_expr_call_tps(e, vmap, funcs, fn_params, ord_map, out));
                for_each_stmt_block(s, false, &mut |b| scan_call_tps(b, vmap, funcs, fn_params, ord_map, out));
            }
        }
    }
}

fn mark_arg_tp(a: &Expr, c_ps: &[BTreeSet<String>], idx: usize, c_ord: &BTreeSet<String>, vmap: &HashMap<String, BTreeSet<String>>, out: &mut BTreeSet<String>)
{
    if c_ps.get(idx).is_some_and(|s| s.iter().any(|t| c_ord.contains(t)))
    {
        if let ExprKind::Name(vn) = &a.kind { if let Some(ts) = vmap.get(vn) { out.extend(ts.iter().cloned()); } }
    }
}

fn scan_expr_call_tps(
    e: &Expr, vmap: &HashMap<String, BTreeSet<String>>,
    funcs: &FnMap<'_>, fn_params: &ParamTpMap,
    ord_map: &HashMap<String, BTreeSet<String>>, out: &mut BTreeSet<String>,
)
{
    if let ExprKind::Call { func, args, keywords } = &e.kind
    {
        if let ExprKind::Name(cn) = &func.kind
        {
            if let (Some(c_ord), Some(c_ps), Some((c_nodes, _, _))) = (ord_map.get(cn), fn_params.get(cn), funcs.get(cn))
            {
                if !c_ord.is_empty()
                {
                    for (i, a) in args.iter().enumerate() { mark_arg_tp(a, c_ps, i, c_ord, vmap, out); }
                    for (kn, a) in keywords
                    {
                        if let Some(idx) = kn.as_deref().and_then(|k| c_nodes.iter().position(|p| p.name == k))
                        { mark_arg_tp(a, c_ps, idx, c_ord, vmap, out); }
                    }
                }
            }
        }
    }
    for_each_expr_child(e, true, &mut |child| scan_expr_call_tps(child, vmap, funcs, fn_params, ord_map, out));
}
