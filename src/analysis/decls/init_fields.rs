//! Auto-collect `self.x: T = val` fields in `__init__` (`#280`) and bind nested classes (`#287`).

use std::collections::{BTreeSet, HashSet};

use crate::analysis::decls::dataclass::DcAliases;
use crate::analysis::decls::decl_bind::resolve_class_full;
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{ExprKind, InterfaceField, Stmt, StmtKind};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{FieldSpec, TType};

/// Collect undeclared `self.<attr>: Type [= val]` fields from `__init__` into `attrs`.
pub(super) fn append_init_ann_fields(
    methods: &[Stmt], existing: &mut Vec<FieldSpec>, cls_env: &TypeEnv,
    diags: &mut Vec<Diagnostic>, filename: &str, tp: &BTreeSet<String>, has_dc: bool,
)
{
    let init_fn = methods.iter().find(|m| matches!(&m.kind, StmtKind::FuncDef { name, decorators, .. } if name == "__init__" && !crate::analysis::decls::overload_bind::is_overload_dec(decorators)));
    if let Some(Stmt { kind: StmtKind::FuncDef { params, body, .. }, .. }) = init_fn
    {
        if let Some(self_name) = params.first().map(|p| p.name.as_str())
        {
            let mut seen: HashSet<String> = existing.iter().map(|f| f.name.clone()).collect();
            let mut found: Vec<(String, crate::syntax::ast::TypeNode, bool)> = Vec::new();
            scan_ann_stmts(body, self_name, &mut seen, &mut found);
            for (fname, type_ann, _) in found
            {
                let ty = resolve_type_node(&type_ann, cls_env, diags, filename, tp, None);
                existing.push(FieldSpec::with_default(fname, ty, true, false, false));
            }
        }
    }
    if has_dc
    {
        if let Some(Stmt { kind: StmtKind::FuncDef { params, body, .. }, .. }) = methods.iter().find(|m| matches!(&m.kind, StmtKind::FuncDef { name, .. } if name == "__post_init__"))
        {
            if let Some(self_name) = params.first().map(|p| p.name.as_str())
            {
                let mut seen: HashSet<String> = existing.iter().map(|f| f.name.clone()).collect();
                let mut found = Vec::new();
                scan_ann_stmts(body, self_name, &mut seen, &mut found);
                for (fname, type_ann, _) in found
                {
                    let ty = resolve_type_node(&type_ann, cls_env, diags, filename, tp, None);
                    existing.push(FieldSpec { name: fname, ty, required: true, is_private: false, has_default: true, dc_init: false, dc_kw_only: None, dc_compare: false, dc_init_only: false, is_class_var: false });
                }
            }
        }
    }
}

/// Collect undeclared `self.<attr>: Type [= val]` as `InterfaceField`s (for `.pyi` stubs).
pub(crate) fn collect_init_ann_interface_fields(methods: &[Stmt], existing: &[InterfaceField]) -> Vec<InterfaceField>
{
    let Some(init_fn) = methods.iter().find(|m| matches!(&m.kind, StmtKind::FuncDef { name, decorators, .. } if name == "__init__" && !crate::analysis::decls::overload_bind::is_overload_dec(decorators))) else { return Vec::new(); };
    let StmtKind::FuncDef { params, body, .. } = &init_fn.kind else { return Vec::new(); };
    let Some(self_name) = params.first().map(|p| p.name.as_str()) else { return Vec::new(); };
    let mut seen: HashSet<String> = existing.iter().map(|f| f.name.clone()).collect();
    let mut found = Vec::new();
    scan_ann_stmts(body, self_name, &mut seen, &mut found);
    found.into_iter().map(|(name, type_ann, _)|
    {
        let span = type_ann.span();
        InterfaceField { id: type_ann.id(), name, type_ann, optional: false, is_private: false, span }
    }).collect()
}

fn scan_ann_stmts(
    stmts: &[Stmt], self_name: &str, seen: &mut HashSet<String>,
    out: &mut Vec<(String, crate::syntax::ast::TypeNode, bool)>,
)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::AnnAssign { target, type_ann, value } =>
            {
                if let ExprKind::Attribute { value: recv, attr } = &target.kind
                {
                    if matches!(&recv.kind, ExprKind::Name(n) if n == self_name) && seen.insert(attr.clone())
                    {
                        out.push((attr.clone(), type_ann.clone(), value.is_some()));
                    }
                }
            }
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
                { scan_ann_stmts(body, self_name, seen, out); scan_ann_stmts(orelse, self_name, seen, out); }
            StmtKind::With { body, .. } => scan_ann_stmts(body, self_name, seen, out),
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                scan_ann_stmts(body, self_name, seen, out);
                for h in handlers { scan_ann_stmts(&h.body, self_name, seen, out); }
                scan_ann_stmts(orelse, self_name, seen, out);
                scan_ann_stmts(finalbody, self_name, seen, out);
            }
            StmtKind::Match { cases, .. } => for c in cases { scan_ann_stmts(&c.body, self_name, seen, out); },
            _ => {}
        }
    }
}

/// Resolve nested `ClassDef` members inside `outer_body`, registering them as `ClassVar` attrs on `outer`.
#[allow(clippy::too_many_arguments)]
pub(super) fn bind_nested_classes(
    outer_name: &str, body: &[Stmt], attrs: &mut Vec<FieldSpec>, cls_env: &mut TypeEnv,
    diags: &mut Vec<Diagnostic>, filename: &str, aliases: Option<&DcAliases>,
)
{
    for s in body
    {
        let StmtKind::ClassDef { name, type_params, type_param_specs, bases, fields, methods, body: nb, decorators, is_private, .. } = &s.kind else { continue; };
        let mut nested_cls = resolve_class_full(name, type_params, type_param_specs, bases, fields, methods, nb, decorators, cls_env, diags, filename, s.span, aliases);
        crate::analysis::decls::legacy_bind::finalize_special_class(s, bases, &mut nested_cls, cls_env, diags, filename);
        if aliases.is_some_and(|a| decorators.iter().any(|d| crate::analysis::decls::dataclass::is_dc_dec(d, a)))
        {
            nested_cls.is_dataclass = true;
            let (ps, _) = crate::analysis::decls::dataclass::synth::collect_dataclass_info(&nested_cls, cls_env);
            if !nested_cls.methods.iter().any(|(mn, _)| mn == "__init__")
            {
                let mut init_ps = vec![crate::types::typesys::ParamType::new("self", TType::TypeRef(nested_cls.def_id.clone()), false)];
                init_ps.extend(ps);
                nested_cls.methods.push(("__init__".into(), crate::types::typesys::FuncType::simple(init_ps, TType::none())));
            }
        }
        let ct = TType::Class(nested_cls.clone());
        cls_env.insert(nested_cls.def_id, ct.clone());
        cls_env.insert(format!("{outer_name}.{name}"), ct.clone());
        attrs.push(FieldSpec
        {
            name: name.clone(), ty: TType::Type(Box::new(ct)), required: true, is_private: *is_private,
            has_default: true, dc_init: false, dc_kw_only: None, dc_compare: false, dc_init_only: false, is_class_var: true,
        });
    }
}

/// Resolve `ClassVar` nested class type `Outer.Inner` for `type_resolve` when not a module path.
pub(crate) fn lookup_nested_class_in_env(name: &str, env: &TypeEnv) -> Option<TType>
{
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() < 2 { return None; }
    let mut cur = env.get(parts[0])?.clone();
    for part in &parts[1..]
    {
        let TType::Class(c) = crate::types::subtyping::resolve_type(&cur, env) else { return None; };
        let f = c.attrs.iter().find(|a| a.name == *part && a.is_class_var)?;
        cur = match &f.ty { TType::Type(inner) => (**inner).clone(), _ => return None };
    }
    Some(cur)
}
