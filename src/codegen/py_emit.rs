//! Python (`.py`) code generation entry point.

use crate::analysis::checker::CheckResult;
use crate::codegen::_stmt_emit::StmtEmitter;
use crate::codegen::emit_common::{assemble_import_header, split_leading_imports};
use crate::codegen::runtime::get_standalone_runtime_source;
use crate::codegen::type_emit::{emit_typed_dict_lines, TypeEmitContext};

/// Emit executable Python 3.12+ code from a checked Tython `CheckResult`.
pub fn emit_python(result: &CheckResult, standalone_runtime: bool) -> String
{
    let mut ctx = TypeEmitContext::new(&result.var_types, &result.type_env);
    ctx.collect_module(&result.module);
    let (leading_imports, rest_body) = split_leading_imports(&result.module.body);
    let mut emitter = StmtEmitter { ctx: &mut ctx, used_runtime: false };
    let body_lines = emitter.emit_block(rest_body, "", &[]);
    let used_runtime = emitter.used_runtime;

    let shapes = ctx.shape_defs.clone();
    let shape_blocks: Vec<String> = shapes
        .iter()
        .map(|(name, fields)| emit_typed_dict_lines(name, &[], fields, &mut ctx).join("\n"))
        .collect();
    let need_runtime_import = used_runtime && !standalone_runtime;
    let header_lines = assemble_import_header(&ctx, leading_imports, need_runtime_import);

    let mut sections: Vec<String> = Vec::new();
    if !header_lines.is_empty() { sections.push(header_lines.join("\n")); }
    if used_runtime && standalone_runtime
    {
        sections.push(get_standalone_runtime_source().trim_end().to_string());
    }
    sections.extend(shape_blocks);
    if !body_lines.is_empty() { sections.push(body_lines.join("\n")); }

    if sections.is_empty() { return String::new(); }
    let mut out = sections[0].clone();
    for sec in &sections[1..]
    {
        let sep = if starts_with_def_or_class(sec) { "\n\n\n" } else { "\n\n" };
        out.push_str(sep);
        out.push_str(sec);
    }
    out.push('\n');
    out
}

fn starts_with_def_or_class(block: &str) -> bool
{
    let first = block.trim_start().lines().next().unwrap_or("");
    first.starts_with("def ")
        || first.starts_with("async def ")
        || first.starts_with("class ")
        || first.starts_with('@')
}
