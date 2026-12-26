//! Infers orderable type-parameter constraints on generic functions (`#180`).

use std::collections::{BTreeSet, HashMap};

use crate::syntax::ast::{CmpOp, Expr, ExprKind, ParamNode, Stmt, StmtKind, TypeNode};

pub(super) fn collect_type_node_tps(node: &TypeNode, tps: &BTreeSet<String>, out: &mut BTreeSet<String>)
{
    match node
    {
        TypeNode::Named { name, args, .. } =>
        {
            if tps.contains(name) { out.insert(name.clone()); }
            for a in args { collect_type_node_tps(a, tps, out); }
        }
        TypeNode::Union { members, .. } => for m in members { collect_type_node_tps(m, tps, out); },
        TypeNode::Callable { params, ret, .. } =>
        {
            for p in params { collect_type_node_tps(p, tps, out); }
            collect_type_node_tps(ret, tps, out);
        }
        TypeNode::DictShape { fields, .. } => for f in fields { collect_type_node_tps(&f.type_node, tps, out); },
        _ => {}
    }
}

fn direct_tp_of_var(expr: &Expr, var_tps: &HashMap<String, BTreeSet<String>>) -> Option<BTreeSet<String>>
{
    match &expr.kind
    {
        ExprKind::Name(n) => var_tps.get(n).cloned(),
        _ => None,
    }
}

fn record_expr(e: &Expr, var_tps: &HashMap<String, BTreeSet<String>>, out: &mut BTreeSet<String>)
{
    if let Some(ts) = direct_tp_of_var(e, var_tps) { out.extend(ts); }
    else
    {
        match &e.kind
        {
            ExprKind::List(es) | ExprKind::Tuple(es) | ExprKind::Set(es) =>
                for sub in es { record_expr(sub, var_tps, out); },
            _ => {}
        }
    }
}

fn scan_expr(e: &Expr, var_tps: &HashMap<String, BTreeSet<String>>, out: &mut BTreeSet<String>)
{
    match &e.kind
    {
        ExprKind::Compare { left, ops, comparators } =>
        {
            let has_ord = ops.iter().any(|op| matches!(op, CmpOp::Lt | CmpOp::LtE | CmpOp::Gt | CmpOp::GtE));
            if has_ord
            {
                record_expr(left, var_tps, out);
                for c in comparators { record_expr(c, var_tps, out); }
            }
            scan_expr(left, var_tps, out);
            for c in comparators { scan_expr(c, var_tps, out); }
        }
        ExprKind::Call { func, args, keywords } =>
        {
            let has_key = keywords.iter().any(|(k, _)| k.as_deref() == Some("key"));
            if !has_key
            {
                if let ExprKind::Name(n) = &func.kind
                {
                    if matches!(n.as_str(), "sorted" | "min" | "max")
                    {
                        for a in args { record_expr(a, var_tps, out); }
                    }
                }
                else if let ExprKind::Attribute { value, attr } = &func.kind
                {
                    if attr == "sort" { record_expr(value, var_tps, out); }
                }
            }
            scan_expr(func, var_tps, out);
            for a in args { scan_expr(a, var_tps, out); }
            for (_, v) in keywords { scan_expr(v, var_tps, out); }
        }
        ExprKind::Binary { left, right, .. } => { scan_expr(left, var_tps, out); scan_expr(right, var_tps, out); }
        ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Starred(operand)
        | ExprKind::NamedExpr { value: operand, .. } => scan_expr(operand, var_tps, out),
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) =>
            for v in values { scan_expr(v, var_tps, out); },
        ExprKind::IfExp { test, body, orelse } =>
        {
            scan_expr(test, var_tps, out); scan_expr(body, var_tps, out); scan_expr(orelse, var_tps, out);
        }
        ExprKind::Dict(entries) => for (k, v) in entries
        {
            if let Some(ke) = k { scan_expr(ke, var_tps, out); }
            scan_expr(v, var_tps, out);
        },
        ExprKind::Attribute { value, .. } => scan_expr(value, var_tps, out),
        ExprKind::Subscript { value, .. } => scan_expr(value, var_tps, out),
        ExprKind::Lambda { body, .. } => scan_expr(body, var_tps, out),
        _ => {}
    }
}

fn scan_stmts(stmts: &[Stmt], var_tps: &mut HashMap<String, BTreeSet<String>>, out: &mut BTreeSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { name, value: Some(v), .. } =>
            {
                scan_expr(v, var_tps, out);
                if let Some(ts) = direct_tp_of_var(v, var_tps) { var_tps.insert(name.clone(), ts); }
            }
            StmtKind::Assign { target, value, .. } =>
            {
                scan_expr(value, var_tps, out);
                if let ExprKind::Name(n) = &target.kind
                {
                    if let Some(ts) = direct_tp_of_var(value, var_tps) { var_tps.insert(n.clone(), ts); }
                }
            }
            StmtKind::ExprStmt(e) | StmtKind::Return { value: Some(e) } => scan_expr(e, var_tps, out),
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } => { scan_expr(test, var_tps, out); scan_stmts(body, var_tps, out); scan_stmts(orelse, var_tps, out); }
            StmtKind::For { iter_expr, body, orelse, .. } => { scan_expr(iter_expr, var_tps, out); scan_stmts(body, var_tps, out); scan_stmts(orelse, var_tps, out); }
            StmtKind::Try { body, handlers, orelse, finalbody } => { scan_stmts(body, var_tps, out); for h in handlers { scan_stmts(&h.body, var_tps, out); } scan_stmts(orelse, var_tps, out); scan_stmts(finalbody, var_tps, out); }
            StmtKind::With { items, body, .. } => { for it in items { scan_expr(&it.context, var_tps, out); } scan_stmts(body, var_tps, out); }
            StmtKind::Match { subject, cases } =>
            {
                scan_expr(subject, var_tps, out);
                for c in cases
                {
                    if let Some(g) = &c.guard { scan_expr(g, var_tps, out); }
                    scan_stmts(&c.body, var_tps, out);
                }
            }
            _ => {}
        }
    }
}

/// Infer generic type parameters that require orderable arguments inside `body` (`#180`).
pub(crate) fn infer_orderable_tps(params: &[ParamNode], body: &[Stmt], type_params: &[String]) -> Vec<String>
{
    if type_params.is_empty() { return Vec::new(); }
    let tp_set: BTreeSet<String> = type_params.iter().cloned().collect();
    let mut var_tps: HashMap<String, BTreeSet<String>> = HashMap::new();
    for p in params
    {
        if let Some(ann) = &p.type_ann
        {
            let mut used = BTreeSet::new();
            collect_type_node_tps(ann, &tp_set, &mut used);
            if !used.is_empty() { var_tps.insert(p.name.clone(), used); }
        }
    }
    if var_tps.is_empty() { return Vec::new(); }
    let mut out = BTreeSet::new();
    scan_stmts(body, &mut var_tps, &mut out);
    type_params.iter().filter(|tp| out.contains(*tp)).cloned().collect()
}

/// Validate inferred type arguments satisfy `fn_t.orderable_tps` at a call site (`#180`).
pub(crate) fn check_orderable_tps(
    fn_t: &crate::types::typesys::FuncType,
    map: &HashMap<String, crate::types::typesys::TType>,
    call: &Expr,
    ctx: &mut crate::analysis::check_ctx::CheckContext,
)
{
    for tp in &fn_t.orderable_tps
    {
        if let Some(arg_t) = map.get(tp)
        {
            let is_obj = matches!(arg_t, crate::types::typesys::TType::TypeRef(n) if n == "object");
            let res_a = crate::types::subtyping::resolve_type(arg_t, &ctx.type_env);
            if (is_obj || !matches!(res_a, crate::types::typesys::TType::Never | crate::types::typesys::TType::Unknown | crate::types::typesys::TType::TypeVar { .. }))
                && !crate::analysis::_cmp_check::is_self_orderable(&res_a, &ctx.type_env)
            {
                let disp = if is_obj { arg_t } else { &res_a };
                ctx.expr_error(call, "TY204", format!("Type argument '{}' for type parameter '{tp}' is not orderable", crate::types::format::format_type(disp)));
            }
        }
    }
}
