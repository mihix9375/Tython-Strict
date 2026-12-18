"""Multi-module .typy and .pyi stub resolution and caching for Tython."""

from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Literal

from tython._pyi_loader import load_pyi_symbols
from tython._scope import Symbol
from tython.diagnostics import Diagnostic
from tython.typesys import FuncType, ModuleType, ParamType, TType, TypeRef

if TYPE_CHECKING:
    from tython.checker import CheckResult


@dataclass(frozen=True, slots=True)
class ModuleExports:
    """Exported symbols, types, privacy set, and diagnostics for a loaded module."""

    name: str
    symbols: dict[str, Symbol]
    type_env: dict[str, TType]
    private_names: frozenset[str]
    source_path: Path
    kind: Literal["typy", "pyi"]
    diagnostics: tuple[Diagnostic, ...] = ()

    def to_module_type(self) -> ModuleType:
        """Convert these module exports into a ModuleType namespace."""
        return ModuleType(
            name=self.name,
            members=tuple((k, s.type) for k, s in self.symbols.items()),
            types=tuple(self.type_env.items()),
            private_names=self.private_names,
        )


def real_file_path(from_file: str | Path | None) -> Path | None:
    """Return resolved Path if from_file refers to a real file location, else None."""
    if from_file is None:
        return None
    raw = str(from_file)
    if not raw or (raw.startswith("<") and raw.endswith(">")):
        return None
    try:
        p = Path(raw)
        if p.is_file() or (p.is_absolute() and p.parent.is_dir()):
            return p.resolve()
    except OSError:
        return None
    return None


def _find_module_file(base: Path) -> Path | None:
    """Return the highest-priority existing .typy or .pyi file for candidate base path."""
    cands = (
        Path(f"{base}.typy"),
        base / "__init__.typy",
        Path(f"{base}.pyi"),
        base / "__init__.pyi",
    )
    for cand in cands:
        try:
            if cand.is_file():
                return cand
        except OSError:
            continue
    return None


def _resolve_func_refs(fn: FuncType, type_env: dict[str, TType]) -> FuncType:
    """Replace top-level TypeRef annotations in an exported FuncType with concrete types."""
    params = tuple(
        ParamType(
            p.name,
            type_env.get(p.type.name, p.type) if isinstance(p.type, TypeRef) else p.type,
            p.has_default,
        )
        for p in fn.params
    )
    ret = type_env.get(fn.ret.name, fn.ret) if isinstance(fn.ret, TypeRef) else fn.ret
    return FuncType(params=params, ret=ret, type_params=fn.type_params)


class ModuleLoader:
    """Resolves, checks, and caches local .typy modules and .pyi stubs."""

    def __init__(self, search_paths: tuple[Path, ...] = ()) -> None:
        self.search_paths: tuple[Path, ...] = tuple(Path(p).resolve() for p in search_paths)
        self.checked_results: dict[Path, CheckResult] = {}
        self._cache: dict[Path, ModuleExports] = {}
        self._loading: set[Path] = set()

    def resolve_path(self, module: str, level: int, from_file: str | Path | None) -> Path | None:
        """Locate the .typy or .pyi file for an import, or None if not found."""
        from_path = real_file_path(from_file)
        from_dir = from_path.parent if from_path is not None else None
        if level > 0:
            if from_dir is None:
                return None
            base = from_dir
            for _ in range(level - 1):
                base = base.parent
            if not module:
                for name in ("__init__.typy", "__init__.pyi"):
                    if (base / name).is_file():
                        return base / name
                return None
            return _find_module_file(base.joinpath(*module.split(".")))

        if not module:
            return None
        roots = ([from_dir] if from_dir is not None else []) + list(self.search_paths)
        parts = module.split(".")
        for root in roots:
            if (found := _find_module_file(root.joinpath(*parts))) is not None:
                return found
        return None

    def resolve(
        self,
        module: str,
        level: int,
        from_file: str | Path | None,
        diagnostics: list[Diagnostic],
        line: int,
        col: int,
    ) -> ModuleExports | None:
        """Resolve and load a module, caching results and detecting circular imports (TY103)."""
        target = self.resolve_path(module, level, from_file)
        if target is None:
            return None
        resolved = target.resolve()
        if resolved in self._cache:
            return self._cache[resolved]
        if resolved in self._loading:
            err_file = str(from_file) if from_file is not None else "<input>"
            diagnostics.append(
                Diagnostic(err_file, line, col, "TY103", f"Circular import involving {module!r}")
            )
            return None
        mod_name = module or resolved.parent.name
        exports = (
            self._load_typy(resolved, mod_name)
            if resolved.suffix == ".typy"
            else self._load_pyi(resolved, mod_name)
        )
        self._cache[resolved] = exports
        return exports

    def _load_typy(self, resolved: Path, mod_name: str) -> ModuleExports:
        """Recursively parse and type-check a .typy dependency."""
        from tython.checker import check_source

        self._loading.add(resolved)
        try:
            res = check_source(resolved.read_text(encoding="utf-8"), str(resolved), loader=self)
        finally:
            self._loading.discard(resolved)
        self.checked_results[resolved] = res
        symbols = {
            k: Symbol(
                s.name,
                _resolve_func_refs(s.type, res.type_env)
                if isinstance(s.type, FuncType)
                else s.type,
                s.kind, s.line, s.col, is_private=s.is_private,
            )
            for k, s in res.symbols.items()
        }
        return ModuleExports(
            name=mod_name, symbols=symbols, type_env=dict(res.type_env),
            private_names=res.private_names, source_path=resolved, kind="typy",
            diagnostics=res.diagnostics,
        )

    def _load_pyi(self, resolved: Path, mod_name: str) -> ModuleExports:
        """Load a .pyi stub file into ModuleExports."""
        symbols, type_env, diags = load_pyi_symbols(resolved)
        return ModuleExports(
            name=mod_name, symbols=symbols, type_env=type_env, private_names=frozenset(),
            source_path=resolved, kind="pyi", diagnostics=diags,
        )
