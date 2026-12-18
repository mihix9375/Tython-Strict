"""Pre-pass AST collector for anonymous DictShapeTypeNodes and @dataclass usage."""

from collections.abc import Callable

from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef, ParamNode
from tython.nodes import (
    ForStmt,
    IfStmt,
    ImportFromStmt,
    ModuleNode,
    Stmt,
    TryStmt,
    TypeAliasStmt,
    VarDeclStmt,
    WhileStmt,
)
from tython.type_nodes import (
    CallableTypeNode,
    DictShapeTypeNode,
    NamedTypeNode,
    TypeNode,
    UnionTypeNode,
)


def collect_module_shapes(
    module: ModuleNode,
    hoist_fn: Callable[[DictShapeTypeNode], str],
) -> bool:
    """Walk module annotations to hoist anonymous DictShapes; return True if @dataclass needed."""
    need_dc = False
    imported_dc = _has_dataclass_import(module.body)

    def walk_type(node: TypeNode) -> None:
        if isinstance(node, DictShapeTypeNode):
            hoist_fn(node)
        elif isinstance(node, UnionTypeNode):
            for m in node.members:
                walk_type(m)
        elif isinstance(node, NamedTypeNode):
            for a in node.args:
                walk_type(a)
        elif isinstance(node, CallableTypeNode):
            for p in node.params:
                walk_type(p)
            walk_type(node.ret)

    def walk_sig(params: tuple[ParamNode, ...], ret: TypeNode | None) -> None:
        for p in params:
            if p.type_ann is not None:
                walk_type(p.type_ann)
        if ret is not None:
            walk_type(ret)

    def walk_stmts(stmts: tuple[Stmt, ...]) -> None:
        nonlocal need_dc
        for stmt in stmts:
            if isinstance(stmt, VarDeclStmt) and stmt.type_ann is not None:
                walk_type(stmt.type_ann)
            elif isinstance(stmt, TypeAliasStmt):
                if isinstance(stmt.value, DictShapeTypeNode):
                    for f in stmt.value.fields:
                        walk_type(f.type_node)
                else:
                    walk_type(stmt.value)
            elif isinstance(stmt, InterfaceDef):
                for fld in stmt.fields:
                    walk_type(fld.type_ann)
                for m in stmt.methods:
                    walk_sig(m.params, m.ret)
            elif isinstance(stmt, FuncDef):
                walk_sig(stmt.params, stmt.ret)
                walk_stmts(stmt.body)
            elif isinstance(stmt, ClassDef):
                if not imported_dc and _has_dataclass_dec(stmt):
                    need_dc = True
                for fld in stmt.fields:
                    if fld.optional:
                        walk_type(fld.type_ann)
                walk_stmts(stmt.body)
            elif isinstance(stmt, IfStmt):
                walk_stmts(stmt.body)
                walk_stmts(stmt.orelse)
            elif isinstance(stmt, (WhileStmt, ForStmt)):
                walk_stmts(stmt.body)
            elif isinstance(stmt, TryStmt):
                walk_stmts(stmt.body)
                for h in stmt.handlers:
                    walk_stmts(h.body)
                walk_stmts(stmt.finalbody)

    walk_stmts(module.body)
    return need_dc


def _has_dataclass_import(stmts: tuple[Stmt, ...]) -> bool:
    """Return True if module already imports dataclass from dataclasses."""
    return any(
        isinstance(s, ImportFromStmt)
        and s.module == "dataclasses"
        and any(n == "dataclass" for n, _ in s.names)
        for s in stmts
    )


def _has_dataclass_dec(cls: ClassDef) -> bool:
    """Return True if ClassDef carries a @dataclass decorator."""
    return any(
        getattr(d, "id", None) == "dataclass"
        or getattr(getattr(d, "func", None), "id", None) == "dataclass"
        for d in cls.decorators
    )
