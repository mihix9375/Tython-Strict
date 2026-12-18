//! Shared formatting helpers for Python and `.pyi` stub emitters.

use crate::codegen::expr_emit::emit_expr;
use crate::codegen::type_emit::{emit_typed_dict_lines, ShapeField, TypeEmitContext};
use crate::syntax::ast::{InterfaceField, InterfaceMethod, ParamNode, TypeNode};

pub use crate::codegen::_import_emit::{
    assemble_import_header, format_import_stmt, split_leading_imports,
};

/// Format function or method parameters into a Python signature list.
pub fn format_params(params: &[ParamNode], ctx: &mut TypeEmitContext<'_>, stub_defaults: bool) -> String
{
    let parts: Vec<String> = params.iter().map(|p|
    {
        let mut item = p.name.clone();
        if let Some(ann) = &p.type_ann { item = format!("{item}: {}", ctx.emit_type_node(ann)); }
        if let Some(def_val) = &p.default
        {
            let def_src = if stub_defaults { "...".into() } else { emit_expr(def_val) };
            item = format!("{item} = {def_src}");
        }
        item
    }).collect();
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
    let tp = if type_params.is_empty() { String::new() } else { format!("[{}]", type_params.join(", ")) };
    let mut lines = vec![format!("class {name}{tp}(Protocol):")];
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
