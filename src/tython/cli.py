"""Command-line interface for Tython (check, build, run, lsp)."""

import argparse

from tython._cli_cmds import cmd_build, cmd_check, cmd_run
from tython.lsp import serve_stdio


def _build_parser() -> argparse.ArgumentParser:
    """Construct the top-level argparse CLI parser."""
    parser = argparse.ArgumentParser(prog="tython", description="Tython typed transpiler CLI")
    sub = parser.add_subparsers(dest="command", required=True)

    chk = sub.add_parser("check", help="Type-check .typy files or directories")
    chk.add_argument("paths", nargs="+", help="Files or directories to check")

    bld = sub.add_parser("build", help="Transpile .typy files to .py (and optionally .pyi)")
    bld.add_argument("paths", nargs="+", help="Files or directories to build")
    bld.add_argument("-o", "--out-dir", dest="out_dir", default=None, help="Output directory")
    bld.add_argument("--emit-pyi", action="store_true", help="Also emit .pyi stub files")
    bld.add_argument(
        "--no-standalone-runtime",
        action="store_true",
        help="Import _tython_check from tython.runtime instead of embedding it",
    )

    run_p = sub.add_parser("run", help="Check, transpile, and run a .typy script")
    run_p.add_argument("file", help="The .typy script to run")
    run_p.add_argument("args", nargs=argparse.REMAINDER, help="Arguments passed to the script")

    lsp_p = sub.add_parser("lsp", help="Start the Tython Language Server (LSP) over stdio")
    lsp_p.add_argument(
        "--stdio",
        action="store_true",
        help="Communicate over standard input/output (default)",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    """CLI entry point for tython check, build, run, and lsp."""
    args = _build_parser().parse_args(argv)
    if args.command == "check":
        return cmd_check(args.paths)
    if args.command == "build":
        return cmd_build(
            args.paths,
            args.out_dir,
            args.emit_pyi,
            standalone_runtime=not args.no_standalone_runtime,
        )
    if args.command == "run":
        return cmd_run(args.file, args.args)
    if args.command == "lsp":
        return serve_stdio()
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
