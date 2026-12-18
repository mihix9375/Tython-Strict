"""Type formatting and union normalization helpers."""

from tython.typesys import (
    NEVER_TYPE,
    ClassType,
    DictType,
    FuncType,
    InterfaceType,
    ListType,
    LiteralType,
    ModuleType,
    NeverType,
    PrimitiveType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    TypeRef,
    TypeVarType,
    UnionType,
    UnknownType,
)


def make_union(*types: TType) -> TType:
    """Construct a normalized union, flattening nested unions and dropping Never."""
    flat: list[TType] = []
    for item in types:
        if isinstance(item, NeverType):
            continue
        if isinstance(item, UnionType):
            for sub in item.members:
                if sub not in flat:
                    flat.append(sub)
        elif item not in flat:
            flat.append(item)
    if not flat:
        return NEVER_TYPE
    if len(flat) == 1:
        return flat[0]
    return UnionType(tuple(flat))


def format_type(t: TType) -> str:
    """Format a TType into a concise human-readable string."""
    if isinstance(t, PrimitiveType):
        return t.name
    if isinstance(t, UnknownType):
        return "unknown"
    if isinstance(t, NeverType):
        return "never"
    if isinstance(t, LiteralType):
        return f"Literal[{t.value!r}]"
    if isinstance(t, (TypeVarType, TypeRef)):
        return t.name
    if isinstance(t, ListType):
        return f"list[{format_type(t.elem)}]"
    if isinstance(t, SetType):
        return f"set[{format_type(t.elem)}]"
    if isinstance(t, DictType):
        return f"dict[{format_type(t.key)}, {format_type(t.value)}]"
    if isinstance(t, TupleType):
        inner = ", ".join(format_type(e) for e in t.elems)
        return f"tuple[{inner}, ...]" if t.variadic else f"tuple[{inner}]"
    if isinstance(t, UnionType):
        return " | ".join(format_type(m) for m in t.members)
    if isinstance(t, TypedDictShape):
        if t.name is not None:
            return t.name
        parts = [
            f"{f.name!r}{'?' if not f.required else ''}: {format_type(f.type)}"
            for f in t.fields
        ]
        return "{ " + ", ".join(parts) + " }"
    if isinstance(t, FuncType):
        args = ", ".join(format_type(p.type) for p in t.params)
        return f"Callable[[{args}], {format_type(t.ret)}]"
    if isinstance(t, (InterfaceType, ClassType)):
        return t.name
    if isinstance(t, ModuleType):
        return f"module {t.name!r}"
    return repr(t)
