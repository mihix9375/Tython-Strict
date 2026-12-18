"""Parser and type extractor for Python .pyi stub files using ast.parse."""

import ast
from pathlib import Path

from tython._pyi_types import attr_chain, resolve_pyi_type, strip_typing_prefix
from tython._scope import Symbol
from tython.diagnostics import Diagnostic
from tython.typesys import (
    NONE_TYPE,
    UNKNOWN_TYPE,
    ClassType,
    FieldSpec,
    FuncType,
    InterfaceType,
    ParamType,
    TType,
    TypedDictShape,
    TypeRef,
)


def load_pyi_symbols(
    path: Path,
) -> tuple[dict[str, Symbol], dict[str, TType], tuple[Diagnostic, ...]]:
    """Parse a .pyi stub file into exported symbols, type_env, and diagnostics."""
    try:
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    except SyntaxError as err:
        return {}, {}, (Diagnostic(str(path), err.lineno or 1, err.offset or 1, "TY001", err.msg),)

    symbols: dict[str, Symbol] = {}
    type_env: dict[str, TType] = {}
    known_tv: set[str] = set()

    for stmt in tree.body:
        if isinstance(stmt, ast.ClassDef):
            type_env[stmt.name] = TypeRef(stmt.name)
        elif isinstance(stmt, ast.TypeAlias):
            type_env[stmt.name.id] = TypeRef(stmt.name.id)
        elif isinstance(stmt, ast.AnnAssign) and isinstance(stmt.target, ast.Name):
            if _base_name(stmt.annotation) == "TypeAlias":
                type_env[stmt.target.id] = TypeRef(stmt.target.id)
        elif isinstance(stmt, ast.Assign) and len(stmt.targets) == 1:
            tgt = stmt.targets[0]
            if (
                isinstance(tgt, ast.Name)
                and isinstance(stmt.value, ast.Call)
                and strip_typing_prefix(attr_chain(stmt.value.func) or "") == "TypeVar"
            ):
                known_tv.add(tgt.id)

    tv_set = frozenset(known_tv)
    for stmt in tree.body:
        if isinstance(stmt, ast.TypeAlias):
            name = stmt.name.id
            tp = tuple(t.name for t in getattr(stmt, "type_params", ()))
            t = resolve_pyi_type(stmt.value, type_env, tv_set | frozenset(tp))
            type_env[name] = t
            symbols[name] = Symbol(name, t, "type_alias", stmt.lineno, stmt.col_offset + 1)
        elif isinstance(stmt, ast.AnnAssign) and isinstance(stmt.target, ast.Name):
            _bind_ann_assign(stmt, stmt.target.id, type_env, symbols, tv_set)
        elif isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
            fn_t = _resolve_func(stmt, type_env, tv_set, self_type=None)
            symbols[stmt.name] = Symbol(stmt.name, fn_t, "func", stmt.lineno, stmt.col_offset + 1)
        elif isinstance(stmt, ast.ClassDef):
            cls_t, kind = _resolve_class(stmt, type_env, tv_set)
            type_env[stmt.name] = cls_t
            symbols[stmt.name] = Symbol(
                stmt.name, cls_t, kind, stmt.lineno, stmt.col_offset + 1  # type: ignore[arg-type]
            )
    return symbols, type_env, ()


def _base_name(expr: ast.expr) -> str:
    """Return stripped top-level name of an annotation or subscript base."""
    target = expr.value if isinstance(expr, ast.Subscript) else expr
    return strip_typing_prefix(attr_chain(target) or "")


def _bind_ann_assign(
    stmt: ast.AnnAssign,
    name: str,
    type_env: dict[str, TType],
    symbols: dict[str, Symbol],
    known_tv: frozenset[str],
) -> None:
    """Bind top-level AnnAssign (TypeAlias, Final, or typed variable) from a .pyi stub."""
    base = _base_name(stmt.annotation)
    line, col = stmt.lineno, stmt.col_offset + 1
    if base == "TypeAlias" and stmt.value is not None:
        t = resolve_pyi_type(stmt.value, type_env, known_tv)
        type_env[name] = t
        symbols[name] = Symbol(name, t, "type_alias", line, col)
    else:
        t = resolve_pyi_type(stmt.annotation, type_env, known_tv)
        kind = "const" if base == "Final" else "let"
        symbols[name] = Symbol(name, t, kind, line, col)


def _resolve_func(
    stmt: ast.FunctionDef | ast.AsyncFunctionDef,
    type_env: dict[str, TType],
    known_tv: frozenset[str],
    self_type: TType | None,
) -> FuncType:
    """Resolve a .pyi function or method definition into a FuncType."""
    pep_tp = tuple(t.name for t in getattr(stmt, "type_params", ()))
    tp_set = known_tv | frozenset(pep_tp)
    args = stmt.args
    pos_args = [*args.posonlyargs, *args.args]
    n_no_def = len(pos_args) - len(args.defaults)
    params: list[ParamType] = []
    for idx, arg in enumerate(pos_args):
        if idx == 0 and self_type is not None and arg.arg in ("self", "cls") and not arg.annotation:
            pt = self_type
        else:
            pt = resolve_pyi_type(arg.annotation, type_env, tp_set, self_type)
        params.append(ParamType(arg.arg, pt, has_default=idx >= n_no_def))
    for arg, kw_def in zip(args.kwonlyargs, args.kw_defaults, strict=True):
        pt = resolve_pyi_type(arg.annotation, type_env, tp_set, self_type)
        params.append(ParamType(arg.arg, pt, has_default=kw_def is not None))
    if args.vararg is not None:
        pt = resolve_pyi_type(args.vararg.annotation, type_env, tp_set, self_type)
        params.append(ParamType(f"*{args.vararg.arg}", pt, has_default=True))
    if args.kwarg is not None:
        pt = resolve_pyi_type(args.kwarg.annotation, type_env, tp_set, self_type)
        params.append(ParamType(f"**{args.kwarg.arg}", pt, has_default=True))
    if stmt.returns is not None:
        ret = resolve_pyi_type(stmt.returns, type_env, tp_set, self_type)
    elif self_type is not None and stmt.name == "__init__":
        ret = NONE_TYPE
    else:
        ret = UNKNOWN_TYPE
    return FuncType(params=tuple(params), ret=ret, type_params=pep_tp)


def _resolve_class(
    stmt: ast.ClassDef, type_env: dict[str, TType], known_tv: frozenset[str]
) -> tuple[TType, str]:
    """Resolve a .pyi ClassDef into InterfaceType, TypedDictShape, or ClassType."""
    base_names = [_base_name(b) for b in stmt.bases]
    pep_tp = tuple(t.name for t in getattr(stmt, "type_params", ()))
    gen_tp = tuple(
        e.id
        for b in stmt.bases
        if isinstance(b, ast.Subscript) and _base_name(b) == "Generic"
        for e in (b.slice.elts if isinstance(b.slice, ast.Tuple) else (b.slice,))
        if isinstance(e, ast.Name)
    )
    type_params = pep_tp or gen_tp
    tp_set = known_tv | frozenset(type_params)
    self_ref = TypeRef(stmt.name)

    if "TypedDict" in base_names:
        total = not any(
            k.arg == "total" and isinstance(k.value, ast.Constant) and k.value.value is False
            for k in stmt.keywords
        )
        td_flds = _extract_fields(stmt.body, type_env, tp_set, self_ref, total)
        return TypedDictShape(stmt.name, td_flds), "type_alias"

    attrs = _extract_fields(stmt.body, type_env, tp_set, self_ref, None)
    methods = tuple(
        (sub.name, _resolve_func(sub, type_env, tp_set, self_ref))
        for sub in stmt.body
        if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef))
    )
    if "Protocol" in base_names:
        return InterfaceType(stmt.name, attrs, methods, type_params), "interface"
    kept = tuple(b for b in base_names if b and b not in ("object", "Generic"))
    return ClassType(stmt.name, attrs, methods, kept, type_params), "class"


def _extract_fields(
    body: list[ast.stmt],
    type_env: dict[str, TType],
    tp_set: frozenset[str],
    self_ref: TType,
    default_req: bool | None,
) -> tuple[FieldSpec, ...]:
    """Extract FieldSpec entries from class/TypedDict/Protocol body AnnAssigns."""
    fields: list[FieldSpec] = []
    for sub in body:
        if not isinstance(sub, ast.AnnAssign) or not isinstance(sub.target, ast.Name):
            continue
        base = _base_name(sub.annotation)
        if default_req is not None:
            req = False if base == "NotRequired" else (True if base == "Required" else default_req)
        else:
            req = sub.value is None
        fld_t = resolve_pyi_type(sub.annotation, type_env, tp_set, self_ref)
        fields.append(FieldSpec(sub.target.id, fld_t, req))
    return tuple(fields)
