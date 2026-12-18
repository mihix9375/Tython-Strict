"""Static type checker entry points for Tython."""

from dataclasses import dataclass, field
from pathlib import Path

from tython._check_ctx import CheckContext
from tython._decl_checker import check_class_def, check_func_def
from tython._stmt_checker import check_block, check_stmt
from tython.binder import Symbol, bind_module
from tython.decl_nodes import ClassDef, FuncDef
from tython.diagnostics import Diagnostic, TythonError
from tython.module_loader import ModuleLoader, real_file_path
from tython.nodes import ImportFromStmt, ImportStmt, ModuleNode
from tython.parser import parse_source
from tython.typesys import ClassType, ParamType, TType


@dataclass(frozen=True, slots=True)
class CheckResult:
    """Result of type-checking a Tython ModuleNode or source string."""

    module: ModuleNode
    diagnostics: tuple[Diagnostic, ...]
    type_env: dict[str, TType]
    expr_types: dict[int, TType]
    var_types: dict[int, TType]
    symbols: dict[str, Symbol] = field(default_factory=dict)
    private_names: frozenset[str] = frozenset()


def check_module(
    module: ModuleNode,
    filename: str = "<input>",
    loader: ModuleLoader | None = None,
    search_paths: tuple[Path, ...] = (),
) -> CheckResult:
    """Bind and strictly type-check a parsed ModuleNode."""
    active_loader = loader if loader is not None else ModuleLoader(search_paths)
    self_path = real_file_path(filename)
    added_loading = False
    if self_path is not None and self_path not in active_loader._loading:
        active_loader._loading.add(self_path)
        added_loading = True
    try:
        return _run_check(module, filename, active_loader, self_path, search_paths)
    finally:
        if added_loading and self_path is not None:
            active_loader._loading.discard(self_path)


def _run_check(
    module: ModuleNode,
    filename: str,
    loader: ModuleLoader,
    self_path: Path | None,
    search_paths: tuple[Path, ...],
) -> CheckResult:
    """Execute binding and statement/declaration checking for a module."""
    bound = bind_module(module, filename, loader=loader, search_paths=search_paths)
    ctx = CheckContext(
        filename=filename,
        scope=bound.scope,
        type_env=dict(bound.type_env),
        diagnostics=list(bound.diagnostics),
        loader=loader,
    )
    _register_dataclasses(module, ctx)

    for stmt in module.body:
        if not isinstance(stmt, (ClassDef, FuncDef, ImportStmt, ImportFromStmt)):
            ctx = check_stmt(stmt, ctx)

    seen_decls: set[str] = set()
    for stmt in module.body:
        if isinstance(stmt, (ClassDef, FuncDef)):
            if stmt.name in seen_decls:
                continue
            seen_decls.add(stmt.name)
            if isinstance(stmt, ClassDef):
                check_class_def(stmt, ctx, check_block)
            else:
                check_func_def(stmt, ctx, check_block)

    priv_names = bound.private_names | frozenset(
        name for name, sym in ctx.scope.symbols.items() if sym.is_private
    )
    res = CheckResult(
        module=module,
        diagnostics=tuple(ctx.diagnostics),
        type_env=ctx.type_env,
        expr_types=ctx.expr_types,
        var_types=ctx.var_types,
        symbols=dict(ctx.scope.symbols),
        private_names=priv_names,
    )
    if self_path is not None and self_path not in loader.checked_results:
        loader.checked_results[self_path] = res
    return res


def _register_dataclasses(module: ModuleNode, ctx: CheckContext) -> None:
    """Pre-register @dataclass constructor parameter lists for top-level classes."""
    for stmt in module.body:
        if not isinstance(stmt, ClassDef):
            continue
        has_init = any(m.name == "__init__" for m in stmt.methods)
        cls_t = ctx.type_env.get(stmt.name)
        if not has_init and isinstance(cls_t, ClassType):
            for dec in stmt.decorators:
                is_dc = (
                    (getattr(dec, "id", None) == "dataclass")
                    or (getattr(getattr(dec, "func", None), "id", None) == "dataclass")
                )
                if is_dc:
                    ctx.dataclass_params[stmt.name] = tuple(
                        ParamType(a.name, a.type, has_default=not a.required) for a in cls_t.attrs
                    )
                    break


def check_source(
    source: str,
    filename: str = "<input>",
    loader: ModuleLoader | None = None,
    search_paths: tuple[Path, ...] = (),
) -> CheckResult:
    """Parse and strictly type-check a Tython source string."""
    try:
        module = parse_source(source, filename)
    except TythonError as err:
        return CheckResult(
            module=ModuleNode(()),
            diagnostics=err.diagnostics,
            type_env={},
            expr_types={},
            var_types={},
        )
    return check_module(module, filename, loader=loader, search_paths=search_paths)
