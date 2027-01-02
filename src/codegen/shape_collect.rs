//! Pre-pass AST collector for anonymous `TypeNode::DictShape` and `@dataclass` usage.

use crate::syntax::ast::{
    DictShapeField, Expr, ExprKind, ModuleNode, ParamNode, Stmt, StmtKind, TypeNode,
};

/// Walk module annotations to hoist anonymous `DictShape` nodes; return `true` if `@dataclass` import is needed.
pub fn collect_module_shapes<F>(module: &ModuleNode, hoist_fn: &mut F) -> bool
where
    F: FnMut(&[DictShapeField]) -> String,
{
    let mut need_dc = false;
    let imported_dc = has_dataclass_import(&module.body);
    walk_stmts(&module.body, imported_dc, &mut need_dc, hoist_fn);
    need_dc
}

fn walk_type<F>(node: &TypeNode, hoist_fn: &mut F)
where
    F: FnMut(&[DictShapeField]) -> String,
{
    match node
    {
        TypeNode::DictShape { fields, .. } => { hoist_fn(fields); }
        TypeNode::Union { members, .. } =>
        {
            for m in members { walk_type(m, hoist_fn); }
        }
        TypeNode::Named { args, .. } =>
        {
            for a in args { walk_type(a, hoist_fn); }
        }
        TypeNode::Callable { params, ret, .. } =>
        {
            for p in params { walk_type(p, hoist_fn); }
            walk_type(ret, hoist_fn);
        }
        TypeNode::Annotated { inner, .. } => walk_type(inner, hoist_fn),
        TypeNode::Literal { .. } | TypeNode::Ellipsis { .. } | TypeNode::EmptyTuple { .. } => {}
    }
}

fn walk_sig<F>(params: &[ParamNode], ret: Option<&TypeNode>, hoist_fn: &mut F)
where
    F: FnMut(&[DictShapeField]) -> String,
{
    for p in params
    {
        if let Some(ann) = &p.type_ann { walk_type(ann, hoist_fn); }
    }
    if let Some(r) = ret { walk_type(r, hoist_fn); }
}

fn walk_stmts<F>(stmts: &[Stmt], imported_dc: bool, need_dc: &mut bool, hoist_fn: &mut F)
where
    F: FnMut(&[DictShapeField]) -> String,
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::VarDecl { type_ann: Some(ann), .. } => walk_type(ann, hoist_fn),
            StmtKind::TypeAlias { value, .. } =>
            {
                if let TypeNode::DictShape { fields, .. } = value
                {
                    for f in fields { walk_type(&f.type_node, hoist_fn); }
                }
                else
                {
                    walk_type(value, hoist_fn);
                }
            }
            StmtKind::InterfaceDef { fields, methods, .. } =>
            {
                for fld in fields { walk_type(&fld.type_ann, hoist_fn); }
                for m in methods { walk_sig(&m.params, m.ret.as_ref(), hoist_fn); }
            }
            StmtKind::FuncDef { params, ret, body, .. } =>
            {
                walk_sig(params, ret.as_ref(), hoist_fn);
                walk_stmts(body, imported_dc, need_dc, hoist_fn);
            }
            StmtKind::ClassDef { fields, body, decorators, .. } =>
            {
                if !imported_dc && has_dataclass_dec(decorators) { *need_dc = true; }
                for fld in fields
                {
                    if fld.optional { walk_type(&fld.type_ann, hoist_fn); }
                }
                walk_stmts(body, imported_dc, need_dc, hoist_fn);
            }
            StmtKind::If { body, orelse, .. } =>
            {
                walk_stmts(body, imported_dc, need_dc, hoist_fn);
                walk_stmts(orelse, imported_dc, need_dc, hoist_fn);
            }
            StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
            {
                walk_stmts(body, imported_dc, need_dc, hoist_fn);
                walk_stmts(orelse, imported_dc, need_dc, hoist_fn);
            }
            StmtKind::With { body, .. } =>
            {
                walk_stmts(body, imported_dc, need_dc, hoist_fn);
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                walk_stmts(body, imported_dc, need_dc, hoist_fn);
                for h in handlers { walk_stmts(&h.body, imported_dc, need_dc, hoist_fn); }
                walk_stmts(orelse, imported_dc, need_dc, hoist_fn);
                walk_stmts(finalbody, imported_dc, need_dc, hoist_fn);
            }
            StmtKind::Match { cases, .. } =>
            {
                for c in cases { walk_stmts(&c.body, imported_dc, need_dc, hoist_fn); }
            }
            _ => {}
        }
    }
}

fn has_dataclass_import(stmts: &[Stmt]) -> bool
{
    stmts.iter().any(|s| match &s.kind
    {
        StmtKind::ImportFrom { module, names, level } =>
            *level == 0 && module == "dataclasses" && names.iter().any(|(n, a)| n == "dataclass" && a.is_none()),
        _ => false,
    })
}

fn has_dataclass_dec(decorators: &[Expr]) -> bool
{
    decorators.iter().any(|d| match &d.kind
    {
        ExprKind::Name(id) => id == "dataclass",
        ExprKind::Call { func, .. } => matches!(&func.kind, ExprKind::Name(id) if id == "dataclass"),
        _ => false,
    })
}
