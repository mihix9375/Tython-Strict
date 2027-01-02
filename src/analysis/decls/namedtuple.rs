//! Synthesis for `NamedTuple`, `class X(TypedDict)`, `NewType`, and legacy `TypeVar`/`ParamSpec` (`#286`).

use std::collections::BTreeSet;

use crate::analysis::modules::pyi::types::{expr_chain, strip_typing_prefix};
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, Stmt, StmtKind, TypeNode};
use crate::syntax::token::Span;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FieldSpec, FuncType, ParamKind, ParamType, TType, TypedDictShape};

fn base_head(expr: &Expr) -> String
{
    let raw = match &expr.kind { ExprKind::Subscript { value, .. } => expr_chain(value).unwrap_or_default(), _ => expr_chain(expr).unwrap_or_default() };
    strip_typing_prefix(&raw).to_string()
}

/// Return `true` if `bases` lists `NamedTuple`.
pub(crate) fn is_namedtuple_base(bases: &[Expr]) -> bool
{
    bases.iter().any(|b| base_head(b) == "NamedTuple")
}

/// Return field types of a `NamedTuple` class (excluding `ClassVar` members like `_fields`).
pub(crate) fn namedtuple_elems(cls: &ClassType) -> Option<Vec<TType>>
{
    if !cls.bases.iter().any(|b| matches!(strip_typing_prefix(b), "NamedTuple")) { return None; }
    Some(cls.attrs.iter().filter(|a| !a.is_class_var).map(|a| a.ty.clone()).collect())
}

/// Return `true` if `ann` is `Final` or `Final[T]` (bare/qualified).
pub(crate) fn is_final_type_node(ann: &TypeNode) -> Option<bool>
{
    let TypeNode::Named { name, args, .. } = ann else { return None; };
    (strip_typing_prefix(name) == "Final").then(|| args.is_empty())
}

/// Return `true` if `ann` is `ClassVar` or `ClassVar[T]` (bare/qualified).
pub(crate) fn is_classvar_type_node(ann: &TypeNode) -> Option<bool>
{
    let TypeNode::Named { name, args, .. } = ann else { return None; };
    (strip_typing_prefix(name) == "ClassVar").then(|| args.is_empty())
}

/// Return `true` if `bases` lists `TypedDict` (or another `TypedDict` class in `env`).
pub(crate) fn is_typeddict_base(bases: &[Expr], env: &TypeEnv) -> bool
{
    bases.iter().any(|b|
    {
        let h = base_head(b);
        h == "TypedDict" || matches!(env.get(&h).map(|t| resolve_type(t, env)), Some(TType::TypedDict(_)))
    })
}

/// Synthesize frozen `NamedTuple` constructor, `_fields`, `_asdict`, `_replace`, `count`, `index`.
pub(crate) fn synthesize_namedtuple(cls: &mut ClassType, diags: &mut Vec<Diagnostic>, filename: &str, span: Span)
{
    cls.is_frozen = true;
    let fields: Vec<FieldSpec> = cls.attrs.iter().filter(|a| !a.is_class_var).cloned().collect();
    let mut first_def: Option<&str> = None;
    for f in &fields
    {
        if f.name.starts_with('_') { diags.push(Diagnostic::error_span(filename, span, "TY204", format!("NamedTuple field '{}' cannot start with '_'", f.name))); }
        let has_d = !f.required || f.has_default;
        if has_d { if first_def.is_none() { first_def = Some(&f.name); } }
        else if let Some(prev) = first_def { diags.push(Diagnostic::error_span(filename, span, "TY204", format!("Non-default namedtuple field '{}' cannot follow default field '{prev}'", f.name))); }
    }
    let fnames: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    cls.match_args = Some(fnames);
    let self_ref = TType::TypeRef(cls.def_id.clone());
    let sp = ParamType::new("self", self_ref.clone(), false);
    let mut init_ps = vec![sp.clone()];
    let mut rep_ps = vec![sp.clone()];
    for f in &fields
    {
        init_ps.push(ParamType::new(f.name.clone(), f.ty.clone(), !f.required || f.has_default));
        rep_ps.push(ParamType::with_kind(f.name.clone(), f.ty.clone(), true, ParamKind::KwOnly));
    }
    let elem_u = if fields.is_empty() { TType::Never } else { make_union(fields.iter().map(|f| f.ty.clone()).collect()) };
    if !cls.methods.iter().any(|(m, _)| m == "__init__") { cls.methods.push(("__init__".into(), FuncType::simple(init_ps, TType::none()))); }
    cls.attrs.push(FieldSpec { name: "_fields".into(), ty: TType::Tuple { elems: vec![TType::str()], variadic: true }, required: true, is_private: false, has_default: true, dc_init: false, dc_kw_only: None, dc_compare: false, dc_init_only: false, is_class_var: true });
    cls.methods.push(("_asdict".into(), FuncType::simple(vec![sp.clone()], TType::Dict(Box::new(TType::str()), Box::new(elem_u.clone())))));
    cls.methods.push(("_replace".into(), FuncType::simple(rep_ps, self_ref)));
    cls.methods.push(("count".into(), FuncType::simple(vec![sp.clone(), ParamType::new("value", TType::Unknown, false)], TType::int())));
    cls.methods.push(("index".into(), FuncType::simple(vec![sp.clone(), ParamType::new("value", TType::Unknown, false)], TType::int())));
    cls.methods.push(("__len__".into(), FuncType::simple(vec![sp.clone()], TType::int())));
    cls.methods.push(("__iter__".into(), FuncType::simple(vec![sp], TType::Iterator(Box::new(elem_u)))));
}

fn td_field_required(ann: &TypeNode, default_total: bool, optional: bool) -> bool
{
    if let TypeNode::Named { name, .. } = ann
    {
        match strip_typing_prefix(name)
        {
            "Required" => return true,
            "NotRequired" => return false,
            _ => {}
        }
    }
    default_total && !optional
}

/// Lower `class Item(TypedDict[, total=False]):` into `TType::TypedDict`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_typeddict_class(
    name: &str, bases: &[Expr], keywords: &[(Option<String>, Expr)], fields: &[InterfaceField],
    body: &[Stmt], env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> TType
{
    let total = !keywords.iter().any(|(k, v)| k.as_deref() == Some("total") && matches!(&v.kind, ExprKind::Bool(false)));
    let mut out_fields: Vec<FieldSpec> = Vec::new();
    for b in bases
    {
        let h = base_head(b);
        if let Some(TType::TypedDict(td)) = env.get(&h).map(|t| resolve_type(t, env))
        {
            for bf in td.fields { if !out_fields.iter().any(|x| x.name == bf.name) { out_fields.push(bf); } }
        }
    }
    let has_def: BTreeSet<&str> = body.iter().filter_map(|s| match &s.kind { StmtKind::VarDecl { name: vn, value: Some(_), .. } => Some(vn.as_str()), _ => None }).collect();
    let empty_tp = BTreeSet::new();
    for f in fields
    {
        let ty = resolve_type_node(&f.type_ann, env, diags, filename, &empty_tp, None);
        let req = td_field_required(&f.type_ann, total, f.optional);
        let fs = FieldSpec::with_default(f.name.clone(), ty, req, false, has_def.contains(f.name.as_str()) || !req);
        if let Some(slot) = out_fields.iter_mut().find(|x| x.name == f.name) { *slot = fs; }
        else { out_fields.push(fs); }
    }
    TType::TypedDict(TypedDictShape { name: Some(name.to_string()), fields: out_fields })
}

/// Parse `UserId = NewType("UserId", int)` into a nominal subtype `ClassType`.
pub(crate) fn try_parse_newtype(
    target_name: &str, value: &Expr, span: Span, env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> Option<ClassType>
{
    let ExprKind::Call { func, args, .. } = &value.kind else { return None; };
    if strip_typing_prefix(&expr_chain(func)?) != "NewType" || args.len() != 2 { return None; }
    let base_tn = crate::analysis::decls::base_bind::expr_to_type_node(&args[1])?;
    let empty_tp = BTreeSet::new();
    let base_ty = resolve_type_node(&base_tn, env, diags, filename, &empty_tp, None);
    let canon = crate::analysis::module_loader::real_file_path(Some(filename)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| filename.to_string());
    let def_id = format!("{canon}#{}:{}:NewType:{target_name}", span.line, span.col);
    let self_ref = TType::TypeRef(def_id.clone());
    let init = FuncType::simple(vec![ParamType::new("self", self_ref, false), ParamType::new("x", base_ty.clone(), false)], TType::none());
    Some(ClassType
    {
        def_id, name: target_name.to_string(), attrs: Vec::new(), methods: vec![("__init__".into(), init)],
        bases: Vec::new(), base_types: vec![base_ty], type_params: Vec::new(), type_args: Vec::new(),
        private_methods: BTreeSet::new(), properties: Vec::new(), static_methods: BTreeSet::new(),
        class_methods: BTreeSet::new(), is_frozen: true, is_dataclass: false, is_ordered: false,
        match_args: None, unsafe_hash: false, dc_eq: true, abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(),
        tp_defaults: Vec::new(), tp_bounds: Vec::new(), enum_members: None, is_enum_flag: false, is_newtype: true,
    })
}

/// Parsed legacy `T = TypeVar(...)` or `P = ParamSpec(...)` declaration.
pub(crate) struct LegacyTypeVar
{
    pub name: String,
    pub is_param_spec: bool,
    pub bound: Option<TType>,
    pub constraints: Vec<TType>,
}

/// Parse `T = TypeVar("T", ...)` or `P = ParamSpec("P")` assignment RHS.
pub(crate) fn try_parse_legacy_tv(
    target_name: &str, value: &Expr, env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> Option<LegacyTypeVar>
{
    let ExprKind::Call { func, args, keywords } = &value.kind else { return None; };
    let head = strip_typing_prefix(&expr_chain(func)?).to_string();
    if head == "ParamSpec" { return Some(LegacyTypeVar { name: target_name.to_string(), is_param_spec: true, bound: None, constraints: Vec::new() }); }
    if head != "TypeVar" { return None; }
    let empty_tp = BTreeSet::new();
    let mut bound = None;
    for (k, v) in keywords
    {
        if k.as_deref() == Some("bound")
        {
            if let Some(tn) = crate::analysis::decls::base_bind::expr_to_type_node(v) { bound = Some(resolve_type_node(&tn, env, diags, filename, &empty_tp, None)); }
        }
    }
    let mut constraints = Vec::new();
    if args.len() >= 3
    {
        for a in &args[1..]
        {
            if let Some(tn) = crate::analysis::decls::base_bind::expr_to_type_node(a) { constraints.push(resolve_type_node(&tn, env, diags, filename, &empty_tp, None)); }
        }
    }
    Some(LegacyTypeVar { name: target_name.to_string(), is_param_spec: false, bound, constraints })
}
