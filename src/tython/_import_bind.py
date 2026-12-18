"""Import binding and dotted ModuleType resolution helpers."""

from collections.abc import Callable
from typing import TYPE_CHECKING

from tython._scope import Scope, Symbol
from tython._type_subst import instantiate_generic
from tython.diagnostics import Diagnostic
from tython.nodes import ImportFromStmt, ImportStmt
from tython.type_nodes import NamedTypeNode, TypeNode
from tython.typesys import UNKNOWN_TYPE, ModuleType, TType, TypeRef

if TYPE_CHECKING:
    from tython.module_loader import ModuleExports, ModuleLoader


def _merge_diags(diagnostics: list[Diagnostic], extra: tuple[Diagnostic, ...]) -> None:
    """Append unique diagnostics from an imported module."""
    existing = set(diagnostics)
    for d in extra:
        if d not in existing:
            diagnostics.append(d)
            existing.add(d)


def _define_sym(
    scope: Scope, sym: Symbol, diagnostics: list[Diagnostic], filename: str
) -> None:
    """Define sym in scope, recording TY101 if already defined locally."""
    if not scope.define(sym):
        diagnostics.append(
            Diagnostic(filename, sym.line, sym.col, "TY101", f"Duplicate name {sym.name!r}")
        )


def bind_import_stmt(
    stmt: ImportStmt | ImportFromStmt,
    scope: Scope,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    loader: "ModuleLoader | None",
) -> None:
    """Bind ImportStmt or ImportFromStmt names using loader when available."""
    if isinstance(stmt, ImportStmt):
        _bind_plain_import(stmt, scope, type_env, diagnostics, filename, loader)
    else:
        _bind_from_import(stmt, scope, type_env, diagnostics, filename, loader)


def _bind_plain_import(
    stmt: ImportStmt,
    scope: Scope,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    loader: "ModuleLoader | None",
) -> None:
    """Bind 'import mod [as alias]' names as ModuleType or fallback UNKNOWN_TYPE."""
    for name, alias in stmt.names:
        if name == "*":
            continue
        bound = alias or name.split(".")[0]
        exports: ModuleExports | None = None
        if loader is not None:
            target_mod = name if alias or "." not in name else bound
            exports = loader.resolve(target_mod, 0, filename, diagnostics, stmt.line, stmt.col)
            if exports is None and "." in name and alias is None:
                sub = loader.resolve(name, 0, filename, diagnostics, stmt.line, stmt.col)
                if sub is not None:
                    _merge_diags(diagnostics, sub.diagnostics)
                    mod_t = ModuleType(bound, ((name.split(".")[1], sub.to_module_type()),))
                    type_env[bound] = mod_t
                    _define_sym(
                        scope, Symbol(bound, mod_t, "import", stmt.line, stmt.col),
                        diagnostics, filename,
                    )
                    continue
        if exports is not None:
            _merge_diags(diagnostics, exports.diagnostics)
            mod_t = exports.to_module_type()
            type_env[bound] = mod_t
            sym = Symbol(bound, mod_t, "import", stmt.line, stmt.col)
        else:
            sym = Symbol(bound, UNKNOWN_TYPE, "import", stmt.line, stmt.col)
        _define_sym(scope, sym, diagnostics, filename)


def _bind_from_import(
    stmt: ImportFromStmt,
    scope: Scope,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    loader: "ModuleLoader | None",
) -> None:
    """Bind 'from mod import ...' with TY211 privacy and TY104 member checks."""
    exports = (
        loader.resolve(stmt.module, stmt.level, filename, diagnostics, stmt.line, stmt.col)
        if loader is not None
        else None
    )
    if exports is not None:
        _merge_diags(diagnostics, exports.diagnostics)
        for name, alias in stmt.names:
            if name == "*":
                for sym_name, sym_obj in exports.symbols.items():
                    if sym_name not in exports.private_names:
                        scope.define(Symbol(sym_name, sym_obj.type, "import", stmt.line, stmt.col))
                        if sym_name in exports.type_env:
                            type_env[sym_name] = exports.type_env[sym_name]
                continue
            bound = alias or name
            if name in exports.private_names:
                msg = f"Cannot import private symbol {name!r} from {stmt.module!r}"
                diagnostics.append(Diagnostic(filename, stmt.line, stmt.col, "TY211", msg))
                sym_t: TType = UNKNOWN_TYPE
            elif name not in exports.symbols and name not in exports.type_env:
                msg = f"Module {stmt.module!r} has no exported member {name!r}"
                diagnostics.append(Diagnostic(filename, stmt.line, stmt.col, "TY104", msg))
                sym_t = UNKNOWN_TYPE
            else:
                sym_t = (
                    exports.symbols[name].type
                    if name in exports.symbols
                    else exports.type_env[name]
                )
                if name in exports.type_env:
                    type_env[bound] = exports.type_env[name]
            _define_sym(
                scope, Symbol(bound, sym_t, "import", stmt.line, stmt.col), diagnostics, filename
            )
        return

    for name, alias in stmt.names:
        if name == "*":
            continue
        bound = alias or name.split(".")[0]
        if loader is not None and not stmt.module and stmt.level > 0:
            sub = loader.resolve(name, stmt.level, filename, diagnostics, stmt.line, stmt.col)
            if sub is not None:
                _merge_diags(diagnostics, sub.diagnostics)
                mod_t = sub.to_module_type()
                type_env[bound] = mod_t
                _define_sym(
                    scope, Symbol(bound, mod_t, "import", stmt.line, stmt.col),
                    diagnostics, filename,
                )
                continue
        _define_sym(
            scope, Symbol(bound, UNKNOWN_TYPE, "import", stmt.line, stmt.col),
            diagnostics, filename,
        )


def resolve_module_type(
    node: NamedTypeNode,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    resolve_arg: Callable[[TypeNode], TType],
) -> TType | None:
    """Resolve 'mod.TypeName' dotted type references against ModuleType in type_env."""
    parts = node.name.split(".")
    if len(parts) < 2 or parts[0] not in type_env:
        return None
    cur: TType = type_env[parts[0]]
    if not isinstance(cur, ModuleType):
        return None
    for part in parts[1:]:
        if not isinstance(cur, ModuleType):
            return None
        if part in cur.private_names:
            msg = f"Type {part!r} is private to module {cur.name!r}"
            diagnostics.append(Diagnostic(filename, node.line, node.col, "TY211", msg))
            return UNKNOWN_TYPE
        t_map = dict(cur.types)
        if part not in t_map:
            msg = f"Module {cur.name!r} has no exported type {part!r}"
            diagnostics.append(Diagnostic(filename, node.line, node.col, "TY102", msg))
            return UNKNOWN_TYPE
        cur = t_map[part]
    if isinstance(cur, ModuleType):
        msg = f"{node.name!r} is a module, not a type"
        diagnostics.append(Diagnostic(filename, node.line, node.col, "TY102", msg))
        return UNKNOWN_TYPE
    if isinstance(cur, TypeRef):
        return cur
    if node.args:
        resolved_args = tuple(resolve_arg(a) for a in node.args)
        return instantiate_generic(cur, resolved_args, diagnostics, filename, node)
    return cur
