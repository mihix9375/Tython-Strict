"""Command handler implementations for tython check, build, and run."""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from tython.checker import CheckResult, check_source
from tython.diagnostics import Diagnostic
from tython.emitter import emit_pyi, emit_python
from tython.module_loader import ModuleLoader


def collect_typy_files(raw_paths: list[str]) -> list[tuple[Path, Path | None]] | None:
    """Resolve input file/directory arguments into deduplicated (file, root_dir) pairs."""
    collected: list[tuple[Path, Path | None]] = []
    seen: set[Path] = set()
    for raw in raw_paths:
        p = Path(raw)
        if not p.exists():
            print(f"error: path not found: {raw}", file=sys.stderr)
            return None
        if p.is_file():
            resolved = p.resolve()
            if resolved not in seen:
                seen.add(resolved)
                collected.append((p, None))
        elif p.is_dir():
            for match in sorted(p.rglob("*.typy")):
                resolved = match.resolve()
                if resolved not in seen:
                    seen.add(resolved)
                    collected.append((match, p))
        else:
            print(f"error: unsupported path: {raw}", file=sys.stderr)
            return None
    if not collected:
        print("error: no .typy files found", file=sys.stderr)
        return None
    return collected


def check_all(
    files: list[tuple[Path, Path | None]],
) -> list[tuple[Path, Path | None, CheckResult]] | None:
    """Type-check all files with a shared ModuleLoader and return None on any error."""
    loader = ModuleLoader()
    results: list[tuple[Path, Path | None, CheckResult]] = []
    seen_diags: set[Diagnostic] = set()
    has_errors = False
    for src_path, root_dir in files:
        resolved = src_path.resolve()
        if resolved in loader.checked_results:
            res = loader.checked_results[resolved]
        else:
            source = src_path.read_text(encoding="utf-8")
            res = check_source(source, str(src_path), loader=loader)
        if res.diagnostics:
            has_errors = True
            for diag in res.diagnostics:
                if diag not in seen_diags:
                    seen_diags.add(diag)
                    print(diag.format(), file=sys.stderr)
        results.append((src_path, root_dir, res))
    return None if has_errors else results


def cmd_check(paths: list[str]) -> int:
    """Execute 'tython check <paths...>'."""
    files = collect_typy_files(paths)
    if files is None:
        return 1
    checked = check_all(files)
    if checked is None:
        return 1
    print(f"Checked {len(checked)} file(s): 0 errors")
    return 0


def cmd_build(
    paths: list[str],
    out_dir: str | None,
    emit_stub: bool,
    standalone_runtime: bool,
) -> int:
    """Execute 'tython build <paths...>'."""
    files = collect_typy_files(paths)
    if files is None:
        return 1
    checked = check_all(files)
    if checked is None:
        return 1
    out_root = Path(out_dir) if out_dir is not None else None
    for src_path, root_dir, res in checked:
        if out_root is not None:
            rel = src_path.relative_to(root_dir) if root_dir is not None else Path(src_path.name)
            dest_base = out_root / rel
        else:
            dest_base = src_path
        py_path = dest_base.with_suffix(".py")
        py_path.parent.mkdir(parents=True, exist_ok=True)
        py_code = emit_python(res, standalone_runtime=standalone_runtime)
        py_path.write_text(py_code, encoding="utf-8")
        if emit_stub:
            pyi_path = dest_base.with_suffix(".pyi")
            pyi_path.write_text(emit_pyi(res), encoding="utf-8")
    print(f"Built {len(checked)} file(s)")
    return 0


def _emit_run_deps(loader: ModuleLoader, main_resolved: Path, tmp_dir: Path) -> None:
    """Emit all resolved local .typy dependencies into matching paths under tmp_dir."""
    roots = (main_resolved.parent, *loader.search_paths)
    for dep_path, dep_res in loader.checked_results.items():
        if dep_path == main_resolved:
            continue
        rel = next(
            (dep_path.relative_to(r) for r in roots if dep_path.is_relative_to(r)),
            Path(dep_path.name),
        )
        dest = (tmp_dir / rel).with_suffix(".py")
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(emit_python(dep_res, standalone_runtime=True), encoding="utf-8")


def cmd_run(file_arg: str, trailing: list[str]) -> int:
    """Execute 'tython run <file.typy> [-- ...]'."""
    src_path = Path(file_arg)
    if not src_path.is_file():
        print(f"error: file not found: {file_arg}", file=sys.stderr)
        return 1
    loader = ModuleLoader()
    res = check_source(src_path.read_text(encoding="utf-8"), str(src_path), loader=loader)
    if res.diagnostics:
        for diag in res.diagnostics:
            print(diag.format(), file=sys.stderr)
        return 1
    args = trailing[1:] if trailing and trailing[0] == "--" else trailing
    py_code = emit_python(res, standalone_runtime=True)
    main_resolved = src_path.resolve()
    with tempfile.TemporaryDirectory() as tmp_dir:
        tmp_root = Path(tmp_dir)
        _emit_run_deps(loader, main_resolved, tmp_root)
        tmp_py = tmp_root / f"{src_path.stem}.py"
        tmp_py.write_text(py_code, encoding="utf-8")
        env = dict(os.environ)
        src_parent = str(main_resolved.parent)
        existing_pp = env.get("PYTHONPATH", "")
        env["PYTHONPATH"] = f"{src_parent}{os.pathsep}{existing_pp}" if existing_pp else src_parent
        proc = subprocess.run([sys.executable, str(tmp_py), *args], env=env, check=False)
        return proc.returncode
