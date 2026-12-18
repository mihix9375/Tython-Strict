"""Shared formatting helpers for Python and .pyi stub emitters."""

import ast
import sys

from tython._type_emit import TypeEmitContext, emit_typed_dict_lines
from tython.decl_nodes import InterfaceDef, InterfaceMethod, ParamNode
from tython.nodes import ImportFromStmt, ImportStmt, Stmt, TypeAliasStmt
from tython.type_nodes import DictShapeTypeNode, TypeNode


def format_params(
    params: tuple[ParamNode, ...],
    ctx: TypeEmitContext,
    *,
    stub_defaults: bool = False,
) -> str:
    """Format function or method parameters into a Python signature list."""
    parts: list[str] = []
    for p in params:
        item = p.name
        if p.type_ann is not None:
            item = f"{item}: {ctx.emit_type_node(p.type_ann)}"
        if p.default is not None:
            default_src = "..." if stub_defaults else ast.unparse(p.default)
            item = f"{item} = {default_src}"
        parts.append(item)
    return ", ".join(parts)


def format_func_header(
    name: str,
    type_params: tuple[str, ...],
    params: tuple[ParamNode, ...],
    ret: TypeNode | None,
    ctx: TypeEmitContext,
    indent: str,
    *,
    is_async: bool = False,
    in_class: bool = False,
    stub_defaults: bool = False,
) -> str:
    """Render a 'def' / 'async def' signature header ending with ':'."""
    prefix = "async def " if is_async else "def "
    tp = f"[{', '.join(type_params)}]" if type_params else ""
    p_str = format_params(params, ctx, stub_defaults=stub_defaults)
    if ret is not None:
        ret_str = f" -> {ctx.emit_type_node(ret)}"
    elif in_class and name == "__init__":
        ret_str = " -> None"
    else:
        ret_str = ""
    return f"{indent}{prefix}{name}{tp}({p_str}){ret_str}:"


def emit_type_alias(stmt: TypeAliasStmt, ctx: TypeEmitContext) -> list[str]:
    """Emit a TypeAliasStmt as TypedDict (for root DictShape) or PEP 695 type alias."""
    if isinstance(stmt.value, DictShapeTypeNode):
        return emit_typed_dict_lines(stmt.name, stmt.type_params, stmt.value.fields, ctx)
    tp = f"[{', '.join(stmt.type_params)}]" if stmt.type_params else ""
    return [f"type {stmt.name}{tp} = {ctx.emit_type_node(stmt.value)}"]


def emit_interface(stmt: InterfaceDef, ctx: TypeEmitContext) -> list[str]:
    """Emit an InterfaceDef as a typing.Protocol class."""
    ctx.needed_typing.add("Protocol")
    tp = f"[{', '.join(stmt.type_params)}]" if stmt.type_params else ""
    lines = [f"class {stmt.name}{tp}(Protocol):"]
    if not stmt.fields and not stmt.methods:
        lines.append("    pass")
        return lines
    for fld in stmt.fields:
        t_str = ctx.emit_type_node(fld.type_ann)
        ann = f"{t_str} | None" if fld.optional else t_str
        lines.append(f"    {fld.name}: {ann}")
    for m in stmt.methods:
        lines.extend(_emit_interface_method(m, ctx))
    return lines


def _emit_interface_method(m: InterfaceMethod, ctx: TypeEmitContext) -> list[str]:
    """Emit a single Protocol method signature with '...' body."""
    hdr = format_func_header(
        m.name, (), m.params, m.ret, ctx, "    ", in_class=True, stub_defaults=True
    )
    return [f"{hdr} ..."]


def format_import_stmt(stmt: ImportStmt | ImportFromStmt) -> str:
    """Render an ImportStmt or ImportFromStmt as Python source."""
    if isinstance(stmt, ImportStmt):
        items = ", ".join(f"{n} as {a}" if a else n for n, a in stmt.names)
        return f"import {items}"
    dots = "." * stmt.level
    items = ", ".join(f"{n} as {a}" if a else n for n, a in stmt.names)
    return f"from {dots}{stmt.module} import {items}"


def split_leading_imports(
    body: tuple[Stmt, ...],
) -> tuple[list[ImportStmt | ImportFromStmt], tuple[Stmt, ...]]:
    """Split contiguous leading import statements from the rest of the module body."""
    idx = 0
    while idx < len(body) and isinstance(body[idx], (ImportStmt, ImportFromStmt)):
        idx += 1
    leading: list[ImportStmt | ImportFromStmt] = [
        s for s in body[:idx] if isinstance(s, (ImportStmt, ImportFromStmt))
    ]
    return leading, body[idx:]


def _format_from_line(mod: str, names: list[str]) -> list[str]:
    """Format 'from mod import ...', wrapping cleanly if over 100 chars."""
    line = f"from {mod} import {', '.join(names)}"
    if len(line) <= 100:
        return [line]
    return [f"from {mod} import (", *(f"    {n}," for n in names), ")"]


def assemble_import_header(
    ctx: TypeEmitContext,
    user_imports: list[ImportStmt | ImportFromStmt],
    include_runtime_import: bool,
) -> list[str]:
    """Assemble sorted, ruff-compliant stdlib, third-party, and local import groups."""
    std_plain: list[str] = []
    std_from: dict[str, set[str]] = {}
    std_from_raw: list[tuple[str, str]] = []
    other_plain: list[str] = []
    other_from: list[tuple[str, str]] = []
    local_from: list[tuple[int, str, str]] = []

    if ctx.needed_abc:
        std_from.setdefault("collections.abc", set()).update(ctx.needed_abc)
    if ctx.needed_dataclasses:
        std_from.setdefault("dataclasses", set()).add("dataclass")
    if ctx.needed_typing:
        std_from.setdefault("typing", set()).update(ctx.needed_typing)
    if include_runtime_import:
        local_from.append((0, "tython.runtime", "from tython.runtime import _tython_check"))

    for imp in user_imports:
        if isinstance(imp, ImportStmt):
            for name, asname in imp.names:
                root = name.split(".")[0]
                line = f"import {name} as {asname}" if asname else f"import {name}"
                (std_plain if root in sys.stdlib_module_names else other_plain).append(line)
            continue
        mod = imp.module
        root = mod.split(".")[0] if mod else ""
        if imp.level > 0 or root == "tython":
            local_from.append((imp.level, mod, format_import_stmt(imp)))
        elif root in sys.stdlib_module_names and all(a is None for _, a in imp.names):
            std_from.setdefault(mod, set()).update(n for n, _ in imp.names)
        elif root in sys.stdlib_module_names:
            std_from_raw.append((mod, format_import_stmt(imp)))
        else:
            other_from.append((mod, format_import_stmt(imp)))

    groups: list[list[str]] = []
    std_lines = sorted(set(std_plain))
    for mod in sorted(std_from):
        std_lines.extend(_format_from_line(mod, sorted(std_from[mod])))
    std_lines.extend(line for _, line in sorted(std_from_raw))
    if std_lines:
        groups.append(std_lines)
    other_lines = sorted(set(other_plain)) + [line for _, line in sorted(other_from)]
    if other_lines:
        groups.append(other_lines)
    if local_from:
        groups.append([line for _, _, line in sorted(local_from)])

    out: list[str] = []
    for idx, grp in enumerate(groups):
        if idx > 0:
            out.append("")
        out.extend(grp)
    return out
