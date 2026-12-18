"""Symbol table, lexical scoping, and top-level declaration binder for Tython."""

from pathlib import Path
from typing import TYPE_CHECKING

from tython._decl_bind import resolve_class, resolve_func_type, resolve_interface
from tython._import_bind import bind_import_stmt
from tython._scope import TYPING_SYMBOLS, BindResult, Scope, Symbol, SymbolKind
from tython._type_resolve import resolve_type_node
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.diagnostics import Diagnostic
from tython.nodes import (
    ImportFromStmt,
    ImportStmt,
    ModuleNode,
    TypeAliasStmt,
    VarDeclStmt,
)
from tython.typesys import TType, TypeRef

if TYPE_CHECKING:
    from tython.module_loader import ModuleLoader


def bind_module(
    module: ModuleNode,
    filename: str = "<input>",
    loader: "ModuleLoader | None" = None,
    search_paths: tuple[Path, ...] = (),
) -> BindResult:
    """Pre-register and resolve all top-level declarations in a ModuleNode."""
    from tython.module_loader import ModuleLoader, real_file_path

    active_loader = loader if loader is not None else ModuleLoader(search_paths)
    self_path = real_file_path(filename)
    added_loading = False
    if self_path is not None and self_path not in active_loader._loading:
        active_loader._loading.add(self_path)
        added_loading = True

    try:
        return _bind_module_body(module, filename, active_loader)
    finally:
        if added_loading and self_path is not None:
            active_loader._loading.discard(self_path)


def _bind_module_body(
    module: ModuleNode,
    filename: str,
    loader: "ModuleLoader",
) -> BindResult:
    """Bind imports and top-level declarations into a Scope and type_env."""
    scope = Scope()
    type_env: dict[str, TType] = {}
    diagnostics: list[Diagnostic] = []
    primary_stmts: set[int] = set()
    seen_names: set[str] = set()
    priv_names: set[str] = set()

    for stmt in module.body:
        if isinstance(stmt, (ImportStmt, ImportFromStmt)):
            bind_import_stmt(stmt, scope, type_env, diagnostics, filename, loader)
            continue
        if isinstance(stmt, VarDeclStmt) and stmt.is_private:
            priv_names.add(stmt.name)
            continue
        if isinstance(stmt, (TypeAliasStmt, InterfaceDef, ClassDef, FuncDef)):
            if stmt.name in seen_names:
                diagnostics.append(
                    Diagnostic(
                        filename, stmt.line, stmt.col, "TY101",
                        f"Duplicate top-level definition {stmt.name!r}",
                    )
                )
                continue
            seen_names.add(stmt.name)
            primary_stmts.add(id(stmt))
            if stmt.is_private:
                priv_names.add(stmt.name)
            if not isinstance(stmt, FuncDef):
                type_env[stmt.name] = TypeRef(stmt.name)

    for stmt in module.body:
        if id(stmt) not in primary_stmts:
            continue
        if isinstance(stmt, TypeAliasStmt):
            resolved = resolve_type_node(
                stmt.value, type_env, diagnostics, filename,
                frozenset(stmt.type_params), alias_name=stmt.name,
            )
            type_env[stmt.name] = resolved
            scope.define(
                Symbol(
                    stmt.name, resolved, "type_alias", stmt.line, stmt.col,
                    is_private=stmt.is_private,
                )
            )
        elif isinstance(stmt, InterfaceDef):
            iface = resolve_interface(stmt, type_env, diagnostics, filename)
            type_env[stmt.name] = iface
            scope.define(
                Symbol(
                    stmt.name, iface, "interface", stmt.line, stmt.col,
                    is_private=stmt.is_private,
                )
            )
        elif isinstance(stmt, ClassDef):
            cls = resolve_class(stmt, type_env, diagnostics, filename)
            type_env[stmt.name] = cls
            scope.define(
                Symbol(
                    stmt.name, cls, "class", stmt.line, stmt.col,
                    is_private=stmt.is_private,
                )
            )
        elif isinstance(stmt, FuncDef):
            fn = resolve_func_type(stmt, type_env, diagnostics, filename)
            scope.define(
                Symbol(
                    stmt.name, fn, "func", stmt.line, stmt.col,
                    is_private=stmt.is_private,
                )
            )

    return BindResult(
        scope=scope,
        type_env=type_env,
        diagnostics=tuple(diagnostics),
        private_names=frozenset(priv_names),
    )


__all__ = [
    "BindResult",
    "Scope",
    "Symbol",
    "SymbolKind",
    "TYPING_SYMBOLS",
    "bind_module",
    "resolve_func_type",
    "resolve_type_node",
]
