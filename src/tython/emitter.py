"""Python (.py) and stub (.pyi) code generation entry points for Tython."""

from tython._emit_common import assemble_import_header, split_leading_imports
from tython._stmt_emit import StmtEmitter
from tython._type_emit import TypeEmitContext, emit_typed_dict_lines
from tython.checker import CheckResult
from tython.pyi_emitter import emit_pyi
from tython.runtime import get_standalone_runtime_source


def _starts_with_def_or_class(block: str) -> bool:
    """Return True if a top-level code block begins with a def, async def, or class."""
    first = block.lstrip().split("\n", 1)[0]
    return first.startswith(("def ", "async def ", "class ", "@"))


def emit_python(result: CheckResult, standalone_runtime: bool = True) -> str:
    """Emit executable Python 3.12+ code from a checked Tython CheckResult."""
    ctx = TypeEmitContext(var_types=result.var_types, type_env=result.type_env)
    ctx.collect_module(result.module)

    leading_imports, rest_body = split_leading_imports(result.module.body)
    stmt_emitter = StmtEmitter(ctx=ctx)
    body_lines = stmt_emitter.emit_block(rest_body, indent="")

    shape_blocks = [
        "\n".join(emit_typed_dict_lines(name, (), fields, ctx))
        for name, fields in ctx.shape_defs
    ]
    need_runtime_import = stmt_emitter.used_runtime and not standalone_runtime
    header_lines = assemble_import_header(
        ctx, leading_imports, include_runtime_import=need_runtime_import
    )

    sections: list[str] = []
    if header_lines:
        sections.append("\n".join(header_lines))
    if stmt_emitter.used_runtime and standalone_runtime:
        sections.append(get_standalone_runtime_source().rstrip())
    sections.extend(shape_blocks)
    if body_lines:
        sections.append("\n".join(body_lines))

    if not sections:
        return ""
    out = [sections[0]]
    for sec in sections[1:]:
        sep = "\n\n\n" if _starts_with_def_or_class(sec) else "\n\n"
        out.append(sep + sec)
    return "".join(out) + "\n"


__all__ = ["emit_pyi", "emit_python"]
