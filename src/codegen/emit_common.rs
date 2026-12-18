//! Shared formatting helpers for Python and `.pyi` stub emitters.

use crate::codegen::expr_emit::emit_expr;
use crate::codegen::type_emit::{emit_typed_dict_lines, ShapeField, TypeEmitContext};
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, InterfaceMethod, ParamKind, ParamNode, TypeNode};

pub use crate::codegen::_import_emit::{
    assemble_import_header, format_import_stmt, split_leading_imports,
};

/// Format function or method parameters into a Python signature list (`#3`).
pub fn format_params(params: &[ParamNode], ctx: &mut TypeEmitContext<'_>, stub_defaults: bool) -> String
{
    let mut parts: Vec<String> = Vec::new();
    let last_pos_only = params.iter().rposition(|p| p.kind == ParamKind::PosOnly);
    let mut seen_star = false;
    for (idx, p) in params.iter().enumerate()
    {
        if p.kind == ParamKind::KwOnly && !seen_star
        {
            parts.push("*".to_string());
            seen_star = true;
        }
        if p.kind == ParamKind::VarArgs { seen_star = true; }
        let mut item = match p.kind
        {
            ParamKind::VarArgs => format!("*{}", p.name),
            ParamKind::KwArgs => format!("**{}", p.name),
            _ => p.name.clone(),
        };
        if let Some(ann) = &p.type_ann { item = format!("{item}: {}", ctx.emit_type_node(ann)); }
        if let Some(def_val) = &p.default
        {
            let def_src = if stub_defaults { "...".into() } else { emit_expr(def_val) };
            item = format!("{item} = {def_src}");
        }
        parts.push(item);
        if last_pos_only == Some(idx) { parts.push("/".to_string()); }
    }
    parts.join(", ")
}

/// Render a `def` / `async def` signature header ending with `:`.
#[allow(clippy::too_many_arguments)]
pub fn format_func_header(
    name: &str,
    type_params: &[String],
    params: &[ParamNode],
    ret: Option<&TypeNode>,
    ctx: &mut TypeEmitContext<'_>,
    indent: &str,
    is_async: bool,
    in_class: bool,
    stub_defaults: bool,
) -> String
{
    let prefix = if is_async { "async def " } else { "def " };
    let tp = if type_params.is_empty() { String::new() } else { format!("[{}]", type_params.join(", ")) };
    let p_str = format_params(params, ctx, stub_defaults);
    let ret_str = if let Some(r) = ret { format!(" -> {}", ctx.emit_type_node(r)) }
    else if in_class && name == "__init__" { " -> None".to_string() }
    else { String::new() };
    format!("{indent}{prefix}{name}{tp}({p_str}){ret_str}:")
}

/// Emit a `TypeAlias` statement as `TypedDict` (for root `DictShape`) or PEP 695 `type` alias.
pub fn emit_type_alias(
    name: &str,
    type_params: &[String],
    value: &TypeNode,
    ctx: &mut TypeEmitContext<'_>,
) -> Vec<String>
{
    if let TypeNode::DictShape { fields, .. } = value
    {
        let norm: Vec<ShapeField> = fields
            .iter()
            .map(|f| (f.key.clone(), ctx.emit_type_node(&f.type_node), f.required))
            .collect();
        return emit_typed_dict_lines(name, type_params, &norm, ctx);
    }
    let tp = if type_params.is_empty() { String::new() } else { format!("[{}]", type_params.join(", ")) };
    vec![format!("type {name}{tp} = {}", ctx.emit_type_node(value))]
}

/// Emit an `InterfaceDef` statement as a `typing.Protocol` class.
pub fn emit_interface(
    name: &str,
    type_params: &[String],
    fields: &[InterfaceField],
    methods: &[InterfaceMethod],
    ctx: &mut TypeEmitContext<'_>,
) -> Vec<String>
{
    ctx.needed_typing.insert("Protocol".into());
    let proto_sym = ctx.typing_sym("Protocol");
    let tp = if type_params.is_empty() { String::new() } else { format!("[{}]", type_params.join(", ")) };
    let mut lines = vec![format!("class {name}{tp}({proto_sym}):")];
    if fields.is_empty() && methods.is_empty()
    {
        lines.push("    pass".into());
        return lines;
    }
    for fld in fields
    {
        let t_str = ctx.emit_type_node(&fld.type_ann);
        let ann = if fld.optional { format!("{t_str} | None") } else { t_str };
        lines.push(format!("    {}: {ann}", fld.name));
    }
    for m in methods
    {
        let hdr = format_func_header(&m.name, &[], &m.params, m.ret.as_ref(), ctx, "    ", false, true, true);
        lines.push(format!("{hdr} ..."));
    }
    lines
}

/// Format a decorator expression, applying `@_tython_dataclass` if `dataclass` collides (#47).
pub(super) fn format_decorator(dec: &Expr, ctx: &TypeEmitContext<'_>) -> String
{
    if ctx.collisions.contains("dataclass")
    {
        match &dec.kind
        {
            ExprKind::Name(id) if id == "dataclass" => return ctx.dataclass_sym(),
            ExprKind::Call { func, args, keywords }
                if matches!(&func.kind, ExprKind::Name(id) if id == "dataclass") =>
            {
                let mut parts: Vec<String> = args.iter().map(emit_expr).collect();
                for (kw, val) in keywords
                {
                    match kw
                    {
                        Some(n) => parts.push(format!("{n}={}", emit_expr(val))),
                        None => parts.push(format!("**{}", emit_expr(val))),
                    }
                }
                return format!("{}({})", ctx.dataclass_sym(), parts.join(", "));
            }
            _ => {}
        }
    }
    emit_expr(dec)
}
