"""Runtime @boundary guard emission and TType-to-spec serialization."""

import ast

from tython.binder import resolve_type_node
from tython.decl_nodes import FuncDef
from tython.runtime import RUNTIME_HELPER_NAME
from tython.typesys import (
    ClassType,
    DictType,
    FuncType,
    InterfaceType,
    ListType,
    LiteralType,
    NeverType,
    PrimitiveType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    TypeRef,
    TypeVarType,
    UnionType,
    UnknownType,
)


def is_boundary_decorator(dec: ast.expr) -> bool:
    """Return True if decorator AST expression represents @boundary."""
    if isinstance(dec, ast.Name):
        return dec.id == "boundary"
    return (
        isinstance(dec, ast.Call)
        and isinstance(dec.func, ast.Name)
        and dec.func.id == "boundary"
    )


def strip_boundary_decorators(decorators: tuple[ast.expr, ...]) -> tuple[bool, list[ast.expr]]:
    """Return (has_boundary, remaining_decorators) with @boundary removed."""
    kept: list[ast.expr] = []
    found = False
    for dec in decorators:
        if is_boundary_decorator(dec):
            found = True
        else:
            kept.append(dec)
    return found, kept


def ttype_to_spec(
    t: TType,
    type_env: dict[str, TType],
    seen: frozenset[str] = frozenset(),
) -> str:
    """Convert a TType into a Python runtime spec expression for _tython_check."""
    if isinstance(t, PrimitiveType):
        return "None" if t.name == "None" else t.name
    if isinstance(t, (UnknownType, NeverType, TypeVarType, FuncType, InterfaceType, ClassType)):
        return "object"
    if isinstance(t, LiteralType):
        return f"('literal', {t.value!r})"
    if isinstance(t, ListType):
        return f"('list', {ttype_to_spec(t.elem, type_env, seen)})"
    if isinstance(t, SetType):
        return f"('set', {ttype_to_spec(t.elem, type_env, seen)})"
    if isinstance(t, DictType):
        k = ttype_to_spec(t.key, type_env, seen)
        v = ttype_to_spec(t.value, type_env, seen)
        return f"('dict', {k}, {v})"
    if isinstance(t, TupleType):
        if t.variadic:
            elem = ttype_to_spec(t.elems[0], type_env, seen) if t.elems else "object"
            return f"tuple[{elem}, ...]"
        if not t.elems:
            return "tuple[()]"
        inner = ", ".join(ttype_to_spec(e, type_env, seen) for e in t.elems)
        return f"tuple[{inner}]"
    if isinstance(t, UnionType):
        if all(isinstance(m, LiteralType) for m in t.members):
            vals = ", ".join(repr(m.value) for m in t.members if isinstance(m, LiteralType))
            return f"('literal', {vals})"
        parts = ", ".join(ttype_to_spec(m, type_env, seen) for m in t.members)
        return f"('union', {parts})"
    if isinstance(t, TypedDictShape):
        next_seen = seen | {t.name} if t.name is not None else seen
        if t.name is not None and t.name in seen:
            return "object"
        entries = ", ".join(
            f"{f.name!r}: ({ttype_to_spec(f.type, type_env, next_seen)}, {f.required})"
            for f in t.fields
        )
        return f"('shape', {{{entries}}})"
    if isinstance(t, TypeRef):
        if t.name in seen or t.name not in type_env:
            return "object"
        return ttype_to_spec(type_env[t.name], type_env, seen | {t.name})
    return "object"


def emit_boundary_checks(
    fn: FuncDef,
    type_env: dict[str, TType],
    indent: str,
    class_tp: tuple[str, ...] = (),
) -> list[str]:
    """Emit _tython_check(...) calls for every non-self, non-unknown typed parameter."""
    tp = frozenset((*class_tp, *fn.type_params))
    lines: list[str] = []
    for idx, p in enumerate(fn.params):
        if idx == 0 and p.name in ("self", "cls"):
            continue
        if p.type_ann is None:
            continue
        resolved = resolve_type_node(p.type_ann, type_env, [], "<emit>", tp)
        if isinstance(resolved, UnknownType):
            continue
        spec = ttype_to_spec(resolved, type_env)
        if p.name.startswith("**"):
            param_var = p.name[2:]
            spec = f"('dict', str, {spec})"
        elif p.name.startswith("*"):
            param_var = p.name[1:]
            spec = f"tuple[{spec}, ...]"
        else:
            param_var = p.name
        label = f"{fn.name}({param_var})"
        single = f"{indent}{RUNTIME_HELPER_NAME}({param_var}, {spec}, {label!r})"
        if len(single) <= 100:
            lines.append(single)
        else:
            inner_indent = indent + "    "
            lines.append(f"{indent}{RUNTIME_HELPER_NAME}(")
            lines.append(f"{inner_indent}{param_var},")
            lines.extend(_wrap_spec(spec, inner_indent, trailing=","))
            lines.append(f"{inner_indent}{label!r},")
            lines.append(f"{indent})")
    return lines


def _split_top_commas(text: str) -> list[str]:
    """Split a Python expression body at top-level commas, respecting quotes and brackets."""
    parts: list[str] = []
    depth = 0
    quote: str | None = None
    escaped = False
    start = 0
    for idx, ch in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == quote:
                quote = None
            continue
        if ch in ("'", '"'):
            quote = ch
        elif ch in ("(", "[", "{"):
            depth += 1
        elif ch in (")", "]", "}"):
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            part = text[start:idx].strip()
            if part:
                parts.append(part)
            start = idx + 1
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _wrap_spec(spec: str, indent: str, trailing: str = "") -> list[str]:
    """Wrap long tuple/dict runtime spec expressions so every line stays <= 100 chars."""
    if len(indent) + len(spec) + len(trailing) <= 100:
        return [f"{indent}{spec}{trailing}"]
    for open_ch, close_ch in (("(", ")"), ("{", "}")):
        if spec.startswith(open_ch) and spec.endswith(close_ch):
            items = _split_top_commas(spec[1:-1])
            if len(items) >= 2 or (len(items) == 1 and len(indent) + len(spec) > 100):
                out = [f"{indent}{open_ch}"]
                for item in items:
                    out.extend(_wrap_spec(item, indent + "    ", trailing=","))
                out.append(f"{indent}{close_ch}{trailing}")
                return out
    return [f"{indent}{spec}{trailing}"]
