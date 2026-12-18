"""Statement-level Python code emission for Tython ASTs."""

import ast
from dataclasses import dataclass

from tython import nodes as nd
from tython._boundary_emit import emit_boundary_checks, strip_boundary_decorators
from tython._emit_common import (
    emit_interface,
    emit_type_alias,
    format_func_header,
    format_import_stmt,
)
from tython._type_emit import TypeEmitContext
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef


@dataclass(slots=True)
class StmtEmitter:
    """Emits Python statements from Tython AST nodes using a TypeEmitContext."""

    ctx: TypeEmitContext
    used_runtime: bool = False

    def emit_block(
        self, stmts: tuple[nd.Stmt, ...], indent: str, *, class_tp: tuple[str, ...] = ()
    ) -> list[str]:
        """Emit a sequence of statements at the given indentation."""
        lines: list[str] = []
        for idx, stmt in enumerate(stmts):
            if not indent and idx > 0 and isinstance(stmt, (ClassDef, FuncDef, InterfaceDef)):
                lines.extend(["", ""])
            elif indent and idx > 0 and isinstance(stmt, FuncDef):
                lines.append("")
            lines.extend(self.emit_stmt(stmt, indent, class_tp=class_tp))
        return lines

    def emit_stmt(
        self, stmt: nd.Stmt, indent: str, *, in_class: bool = False, class_tp: tuple[str, ...] = ()
    ) -> list[str]:
        """Emit a single Tython statement into Python source lines."""
        if isinstance(stmt, (nd.ImportStmt, nd.ImportFromStmt)):
            return [f"{indent}{format_import_stmt(stmt)}"]
        if isinstance(stmt, nd.TypeAliasStmt):
            return [f"{indent}{ln}" for ln in emit_type_alias(stmt, self.ctx)]
        if isinstance(stmt, InterfaceDef):
            return [f"{indent}{ln}" for ln in emit_interface(stmt, self.ctx)]
        if isinstance(stmt, nd.VarDeclStmt):
            ann = self.ctx.format_var_annotation(stmt)
            if stmt.value is not None:
                return [f"{indent}{stmt.name}: {ann} = {ast.unparse(stmt.value)}"]
            return [f"{indent}{stmt.name}: {ann}"]
        if isinstance(stmt, nd.AssignStmt):
            op = stmt.op or "="
            return [f"{indent}{ast.unparse(stmt.target)} {op} {ast.unparse(stmt.value)}"]
        if isinstance(stmt, nd.ReturnStmt):
            val = f" {ast.unparse(stmt.value)}" if stmt.value is not None else ""
            return [f"{indent}return{val}"]
        if isinstance(stmt, nd.RaiseStmt):
            exc = f" {ast.unparse(stmt.exc)}" if stmt.exc is not None else ""
            return [f"{indent}raise{exc}"]
        if isinstance(stmt, nd.ExprStmt):
            return [f"{indent}{ast.unparse(stmt.value)}"]
        if isinstance(stmt, nd.PassStmt):
            return [f"{indent}pass"]
        if isinstance(stmt, nd.BreakStmt):
            return [f"{indent}break"]
        if isinstance(stmt, nd.ContinueStmt):
            return [f"{indent}continue"]
        if isinstance(stmt, nd.IfStmt):
            return self._emit_if(stmt, indent, class_tp=class_tp)
        if isinstance(stmt, nd.WhileStmt):
            hdr = f"{indent}while {ast.unparse(stmt.test)}:"
            return [hdr, *self.emit_block(stmt.body, indent + "    ", class_tp=class_tp)]
        if isinstance(stmt, nd.ForStmt):
            hdr = f"{indent}for {ast.unparse(stmt.target)} in {ast.unparse(stmt.iter_expr)}:"
            return [hdr, *self.emit_block(stmt.body, indent + "    ", class_tp=class_tp)]
        if isinstance(stmt, nd.TryStmt):
            return self._emit_try(stmt, indent, class_tp=class_tp)
        if isinstance(stmt, nd.MatchStmt):
            return self._emit_match(stmt, indent, class_tp=class_tp)
        if isinstance(stmt, FuncDef):
            return self._emit_func(stmt, indent, in_class=in_class, class_tp=class_tp)
        if isinstance(stmt, ClassDef):
            return self._emit_class(stmt, indent)
        return []

    def _emit_if(self, stmt: nd.IfStmt, indent: str, *, class_tp: tuple[str, ...]) -> list[str]:
        """Emit if / elif / else chains."""
        lines = [
            f"{indent}if {ast.unparse(stmt.test)}:",
            *self.emit_block(stmt.body, indent + "    ", class_tp=class_tp),
        ]
        orelse = stmt.orelse
        while len(orelse) == 1 and isinstance(orelse[0], nd.IfStmt):
            sub = orelse[0]
            lines.append(f"{indent}elif {ast.unparse(sub.test)}:")
            lines.extend(self.emit_block(sub.body, indent + "    ", class_tp=class_tp))
            orelse = sub.orelse
        if orelse:
            lines.append(f"{indent}else:")
            lines.extend(self.emit_block(orelse, indent + "    ", class_tp=class_tp))
        return lines

    def _emit_try(self, stmt: nd.TryStmt, indent: str, *, class_tp: tuple[str, ...]) -> list[str]:
        """Emit try / except / finally block."""
        lines = [f"{indent}try:", *self.emit_block(stmt.body, indent + "    ", class_tp=class_tp)]
        for h in stmt.handlers:
            if h.exc_type is not None and h.name is not None:
                hdr = f"{indent}except {ast.unparse(h.exc_type)} as {h.name}:"
            elif h.exc_type is not None:
                hdr = f"{indent}except {ast.unparse(h.exc_type)}:"
            else:
                hdr = f"{indent}except:"
            lines.append(hdr)
            lines.extend(self.emit_block(h.body, indent + "    ", class_tp=class_tp))
        if stmt.finalbody:
            lines.append(f"{indent}finally:")
            lines.extend(self.emit_block(stmt.finalbody, indent + "    ", class_tp=class_tp))
        return lines

    def _emit_match(
        self, stmt: nd.MatchStmt, indent: str, *, class_tp: tuple[str, ...]
    ) -> list[str]:
        """Emit match / case pattern-matching blocks."""
        lines = [f"{indent}match {ast.unparse(stmt.subject)}:"]
        c_indent, b_indent = indent + "    ", indent + "        "
        for c in stmt.cases:
            guard = f" if {ast.unparse(c.guard)}" if c.guard is not None else ""
            lines.append(f"{c_indent}case {ast.unparse(c.pattern)}{guard}:")
            lines.extend(self.emit_block(c.body, b_indent, class_tp=class_tp))
        return lines

    def _emit_func(
        self, stmt: FuncDef, indent: str, *, in_class: bool, class_tp: tuple[str, ...]
    ) -> list[str]:
        """Emit function or method definition, injecting @boundary checks when decorated."""
        has_boundary, kept_decs = strip_boundary_decorators(stmt.decorators)
        lines = [f"{indent}@{ast.unparse(d)}" for d in kept_decs]
        lines.append(
            format_func_header(
                stmt.name, stmt.type_params, stmt.params, stmt.ret, self.ctx, indent,
                is_async=stmt.is_async, in_class=in_class,
            )
        )
        body_indent = indent + "    "
        checks: list[str] = []
        if has_boundary:
            checks = emit_boundary_checks(stmt, self.ctx.type_env, body_indent, class_tp=class_tp)
            if checks:
                self.used_runtime = True
        rest_body = stmt.body
        if checks and rest_body and _is_docstring_stmt(rest_body[0]):
            lines.extend(self.emit_stmt(rest_body[0], body_indent, class_tp=class_tp))
            rest_body = rest_body[1:]
        lines.extend(checks)
        if rest_body:
            lines.extend(self.emit_block(rest_body, body_indent, class_tp=class_tp))
        elif not checks:
            lines.append(f"{body_indent}pass")
        return lines

    def _emit_class(self, stmt: ClassDef, indent: str) -> list[str]:
        """Emit class definition with optional InterfaceFields and body statements."""
        lines = [f"{indent}@{ast.unparse(d)}" for d in stmt.decorators]
        tp = f"[{', '.join(stmt.type_params)}]" if stmt.type_params else ""
        bases = f"({', '.join(ast.unparse(b) for b in stmt.bases)})" if stmt.bases else ""
        lines.append(f"{indent}class {stmt.name}{tp}{bases}:")
        body_indent = indent + "    "
        body = list(stmt.body)
        emitted: list[str] = []
        if body and _is_docstring_stmt(body[0]):
            emitted.extend(self.emit_stmt(body.pop(0), body_indent))
        non_methods = [s for s in body if not isinstance(s, FuncDef)]
        methods = [s for s in body if isinstance(s, FuncDef)]
        opt_fields = [f for f in stmt.fields if f.optional]
        if opt_fields:
            non_methods = [s for s in non_methods if not isinstance(s, nd.PassStmt)]
        for s in non_methods:
            emitted.extend(self.emit_stmt(s, body_indent, in_class=True, class_tp=stmt.type_params))
        for fld in opt_fields:
            t_str = self.ctx.emit_type_node(fld.type_ann)
            emitted.append(f"{body_indent}{fld.name}: {t_str} | None = None")
        for m in methods:
            if emitted:
                emitted.append("")
            emitted.extend(self.emit_stmt(m, body_indent, in_class=True, class_tp=stmt.type_params))
        lines.extend(emitted if emitted else [f"{body_indent}pass"])
        return lines


def _is_docstring_stmt(stmt: nd.Stmt) -> bool:
    """Return True if stmt is a standalone string literal expression (docstring)."""
    return (
        isinstance(stmt, nd.ExprStmt)
        and isinstance(stmt.value, ast.Constant)
        and isinstance(stmt.value.value, str)
    )
