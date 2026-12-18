"""Python stub (.pyi) code generator for Tython."""

import ast
import re

from tython._boundary_emit import strip_boundary_decorators
from tython._emit_common import (
    assemble_import_header,
    emit_interface,
    emit_type_alias,
    format_func_header,
    split_leading_imports,
)
from tython._type_emit import TypeEmitContext, emit_typed_dict_lines
from tython.checker import CheckResult
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.nodes import ImportFromStmt, ImportStmt, Stmt, TypeAliasStmt, VarDeclStmt


def emit_pyi(result: CheckResult) -> str:
    """Emit a clean PEP 484 / PEP 695 .pyi stub file from a CheckResult."""
    ctx = TypeEmitContext(var_types=result.var_types, type_env=result.type_env)
    ctx.collect_module(result.module)

    leading_imports, rest_body = split_leading_imports(result.module.body)
    body_sections: list[list[str]] = []

    for stmt in rest_body:
        sec = _emit_stub_stmt(stmt, ctx, indent="", in_class=False)
        if sec:
            body_sections.append(sec)

    shape_sections = [
        emit_typed_dict_lines(name, (), fields, ctx) for name, fields in ctx.shape_defs
    ]
    used_text = "\n".join(
        "\n".join(sec) for sec in (*shape_sections, *body_sections)
    )
    used_imports = _filter_used_imports(leading_imports, used_text)
    header = assemble_import_header(ctx, used_imports, include_runtime_import=False)

    parts: list[str] = []
    if header:
        parts.append("\n".join(header))
    for sec in shape_sections:
        parts.append("\n".join(sec))
    for sec in body_sections:
        parts.append("\n".join(sec))

    if not parts:
        return ""
    return "\n\n".join(parts) + "\n"


def _emit_stub_stmt(
    stmt: Stmt, ctx: TypeEmitContext, *, indent: str, in_class: bool
) -> list[str]:
    """Emit a single statement as a .pyi stub declaration, or [] if non-declarative."""
    if getattr(stmt, "is_private", False):
        return []
    if isinstance(stmt, TypeAliasStmt):
        return [f"{indent}{ln}" for ln in emit_type_alias(stmt, ctx)]
    if isinstance(stmt, InterfaceDef):
        return [f"{indent}{ln}" for ln in emit_interface(stmt, ctx)]
    if isinstance(stmt, VarDeclStmt):
        return [_emit_stub_var(stmt, ctx, indent)]
    if isinstance(stmt, FuncDef):
        return _emit_stub_func(stmt, ctx, indent=indent, in_class=in_class)
    if isinstance(stmt, ClassDef):
        return _emit_stub_class(stmt, ctx, indent=indent)
    return []


def _emit_stub_var(stmt: VarDeclStmt, ctx: TypeEmitContext, indent: str) -> str:
    """Emit a variable stub declaration (name: Final[T] or name: T)."""
    return f"{indent}{stmt.name}: {ctx.format_var_annotation(stmt)}"


def _emit_stub_func(
    stmt: FuncDef, ctx: TypeEmitContext, *, indent: str, in_class: bool
) -> list[str]:
    """Emit a function or method stub signature with '...' body."""
    _, kept_decs = strip_boundary_decorators(stmt.decorators)
    lines = [f"{indent}@{ast.unparse(d)}" for d in kept_decs]
    hdr = format_func_header(
        stmt.name, stmt.type_params, stmt.params, stmt.ret, ctx, indent,
        is_async=stmt.is_async, in_class=in_class, stub_defaults=True,
    )
    lines.append(f"{hdr} ...")
    return lines


def _emit_stub_class(stmt: ClassDef, ctx: TypeEmitContext, *, indent: str) -> list[str]:
    """Emit a class stub declaration with fields and method signatures."""
    lines = [f"{indent}@{ast.unparse(d)}" for d in stmt.decorators]
    tp = f"[{', '.join(stmt.type_params)}]" if stmt.type_params else ""
    bases = f"({', '.join(ast.unparse(b) for b in stmt.bases)})" if stmt.bases else ""
    lines.append(f"{indent}class {stmt.name}{tp}{bases}:")
    body_indent = indent + "    "
    inner: list[str] = []
    for s in stmt.body:
        if isinstance(s, VarDeclStmt) and not s.is_private:
            inner.append(_emit_stub_var(s, ctx, body_indent))
    for fld in stmt.fields:
        if fld.optional and not fld.is_private:
            t_str = ctx.emit_type_node(fld.type_ann)
            inner.append(f"{body_indent}{fld.name}: {t_str} | None")
    for s in stmt.body:
        if isinstance(s, FuncDef) and not s.is_private:
            inner.extend(_emit_stub_func(s, ctx, indent=body_indent, in_class=True))
    if not inner:
        lines[-1] = f"{lines[-1]} ..."
    else:
        lines.extend(inner)
    return lines


def _filter_used_imports(
    imports: list[ImportStmt | ImportFromStmt], used_text: str
) -> list[ImportStmt | ImportFromStmt]:
    """Keep only imported symbols referenced in the emitted .pyi stub body."""
    if not used_text:
        return []
    kept: list[ImportStmt | ImportFromStmt] = []
    for imp in imports:
        if isinstance(imp, ImportStmt):
            used = [
                (name, alias)
                for name, alias in imp.names
                if re.search(rf"\b{re.escape(alias or name.split('.')[0])}\b", used_text)
            ]
            if used:
                kept.append(ImportStmt(tuple(used), imp.line, imp.col))
        else:
            used = [
                (name, alias)
                for name, alias in imp.names
                if name == "*" or re.search(rf"\b{re.escape(alias or name)}\b", used_text)
            ]
            if used:
                kept.append(ImportFromStmt(imp.module, tuple(used), imp.level, imp.line, imp.col))
    return kept
