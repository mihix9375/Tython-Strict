"""Type annotation emission and anonymous DictShape hoisting for Tython."""

from dataclasses import dataclass, field

from tython import typesys as ts
from tython._shape_collect import collect_module_shapes
from tython.nodes import ModuleNode, VarDeclStmt
from tython.type_nodes import (
    CallableTypeNode,
    DictShapeFieldNode,
    DictShapeTypeNode,
    EllipsisTypeNode,
    LiteralTypeNode,
    NamedTypeNode,
    TypeNode,
    UnionTypeNode,
)

_BUILTIN_ALIASES: dict[str, str] = {
    "List": "list", "typing.List": "list",
    "Dict": "dict", "typing.Dict": "dict",
    "Set": "set", "typing.Set": "set",
    "Tuple": "tuple", "typing.Tuple": "tuple",
    "Type": "type", "typing.Type": "type",
}
_TYPING_DIRECT: dict[str, str] = {
    "Any": "Any", "typing.Any": "Any",
    "Final": "Final", "typing.Final": "Final",
    "Protocol": "Protocol", "typing.Protocol": "Protocol",
    "TypedDict": "TypedDict", "typing.TypedDict": "TypedDict",
    "ClassVar": "ClassVar", "typing.ClassVar": "ClassVar",
    "Self": "Self", "typing.Self": "Self",
}
_NEVER_NAMES = frozenset({"never", "Never", "typing.Never", "NoReturn", "typing.NoReturn"})

type ShapeFields = tuple[tuple[str, str, bool], ...]


@dataclass(slots=True)
class TypeEmitContext:
    """Tracks hoisted TypedDict shapes and required imports during code generation."""

    var_types: dict[int, ts.TType]
    type_env: dict[str, ts.TType]
    needed_abc: set[str] = field(default_factory=set)
    needed_typing: set[str] = field(default_factory=set)
    needed_dataclasses: bool = False
    shape_map: dict[ShapeFields, str] = field(default_factory=dict)
    shape_defs: list[tuple[str, ShapeFields]] = field(default_factory=list)

    def collect_module(self, module: ModuleNode) -> None:
        """Pre-collect anonymous DictShapeTypeNodes and @dataclass usage across a module."""
        self.needed_dataclasses = collect_module_shapes(module, self.hoist_shape)

    def hoist_shape(self, node: DictShapeTypeNode) -> str:
        """Register an anonymous DictShapeTypeNode and return its _TythonDict_N name."""
        sig: ShapeFields = tuple(
            (f.key, self.emit_type_node(f.type_node), f.required) for f in node.fields
        )
        if sig in self.shape_map:
            return self.shape_map[sig]
        name = f"_TythonDict_{len(self.shape_defs) + 1}"
        self.needed_typing.add("TypedDict")
        if any(not req for _, _, req in sig):
            self.needed_typing.add("NotRequired")
        self.shape_map[sig] = name
        self.shape_defs.append((name, sig))
        return name

    def emit_type_node(self, node: TypeNode) -> str:
        """Render a TypeNode AST into a Python 3.12+ type annotation string."""
        if isinstance(node, DictShapeTypeNode):
            return self.hoist_shape(node)
        if isinstance(node, LiteralTypeNode):
            self.needed_typing.add("Literal")
            return f"Literal[{node.value!r}]"
        if isinstance(node, EllipsisTypeNode):
            return "..."
        if isinstance(node, UnionTypeNode):
            if all(isinstance(m, LiteralTypeNode) for m in node.members):
                self.needed_typing.add("Literal")
                vals = ", ".join(
                    repr(m.value) for m in node.members if isinstance(m, LiteralTypeNode)
                )
                return f"Literal[{vals}]"
            return " | ".join(self.emit_type_node(m) for m in node.members)
        if isinstance(node, CallableTypeNode):
            self.needed_abc.add("Callable")
            if len(node.params) == 1 and isinstance(node.params[0], EllipsisTypeNode):
                args_str = "..."
            else:
                args_str = f"[{', '.join(self.emit_type_node(p) for p in node.params)}]"
            return f"Callable[{args_str}, {self.emit_type_node(node.ret)}]"
        if isinstance(node, NamedTypeNode):
            return self._emit_named(node)
        return "object"

    def _emit_named(self, node: NamedTypeNode) -> str:
        """Render a NamedTypeNode into a Python 3.12+ type string."""
        name = node.name
        if name == "unknown":
            return "object"
        if name in _NEVER_NAMES:
            self.needed_typing.add("Never")
            return "Never"
        if name in ("Union", "typing.Union"):
            return " | ".join(self.emit_type_node(a) for a in node.args)
        if name in ("Optional", "typing.Optional") and node.args:
            return f"{self.emit_type_node(node.args[0])} | None"
        if name in _TYPING_DIRECT:
            base = _TYPING_DIRECT[name]
            self.needed_typing.add(base)
        else:
            base = _BUILTIN_ALIASES.get(name, name)
        if node.args:
            return f"{base}[{', '.join(self.emit_type_node(a) for a in node.args)}]"
        return base

    def emit_ttype(self, t: ts.TType) -> str | None:
        """Render an inferred TType for variable annotations, or None if opaque."""
        if isinstance(t, (ts.UnknownType, ts.NeverType)):
            return None
        if isinstance(t, ts.PrimitiveType):
            return t.name
        if isinstance(t, ts.LiteralType):
            self.needed_typing.add("Literal")
            return f"Literal[{t.value!r}]"
        if isinstance(t, (ts.TypeVarType, ts.TypeRef, ts.InterfaceType, ts.ClassType)):
            return t.name
        if isinstance(t, ts.ListType):
            return f"list[{self.emit_ttype(t.elem) or 'object'}]"
        if isinstance(t, ts.SetType):
            return f"set[{self.emit_ttype(t.elem) or 'object'}]"
        if isinstance(t, ts.DictType):
            k = self.emit_ttype(t.key) or "object"
            v = self.emit_ttype(t.value) or "object"
            return f"dict[{k}, {v}]"
        if isinstance(t, ts.TupleType):
            if t.variadic:
                elem = (self.emit_ttype(t.elems[0]) if t.elems else None) or "object"
                return f"tuple[{elem}, ...]"
            if not t.elems:
                return "tuple[()]"
            return f"tuple[{', '.join(self.emit_ttype(e) or 'object' for e in t.elems)}]"
        if isinstance(t, ts.UnionType):
            if all(isinstance(m, ts.LiteralType) for m in t.members):
                self.needed_typing.add("Literal")
                vals = ", ".join(repr(m.value) for m in t.members if isinstance(m, ts.LiteralType))
                return f"Literal[{vals}]"
            return " | ".join(self.emit_ttype(m) or "object" for m in t.members)
        if isinstance(t, ts.TypedDictShape):
            return t.name
        if isinstance(t, ts.FuncType):
            self.needed_abc.add("Callable")
            args = ", ".join(self.emit_ttype(p.type) or "object" for p in t.params)
            return f"Callable[[{args}], {self.emit_ttype(t.ret) or 'object'}]"
        return None

    def format_var_annotation(self, stmt: VarDeclStmt) -> str:
        """Compute the emitted type annotation string for a VarDeclStmt."""
        if stmt.type_ann is not None:
            t_str: str | None = self.emit_type_node(stmt.type_ann)
        else:
            inferred = self.var_types.get(id(stmt))
            t_str = self.emit_ttype(inferred) if inferred is not None else None
        if stmt.kind == "const":
            self.needed_typing.add("Final")
            return f"Final[{t_str}]" if t_str is not None else "Final"
        return t_str if t_str is not None else "object"


def emit_typed_dict_lines(
    name: str,
    type_params: tuple[str, ...],
    fields: tuple[DictShapeFieldNode, ...] | ShapeFields,
    ctx: TypeEmitContext,
) -> list[str]:
    """Render a TypedDict class definition from DictShape fields."""
    ctx.needed_typing.add("TypedDict")
    tp = f"[{', '.join(type_params)}]" if type_params else ""
    lines = [f"class {name}{tp}(TypedDict):"]
    if not fields:
        lines.append("    pass")
        return lines
    for item in fields:
        if isinstance(item, DictShapeFieldNode):
            key, t_str, req = item.key, ctx.emit_type_node(item.type_node), item.required
        else:
            key, t_str, req = item
        if not req:
            ctx.needed_typing.add("NotRequired")
            lines.append(f"    {key}: NotRequired[{t_str}]")
        else:
            lines.append(f"    {key}: {t_str}")
    return lines
