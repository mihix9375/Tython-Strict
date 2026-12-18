"""Built-in method signatures for primitive and container types."""

from tython.type_ops import make_union
from tython.typesys import (
    BOOL_TYPE,
    BYTES_TYPE,
    INT_TYPE,
    NONE_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    DictType,
    FuncType,
    ListType,
    ParamType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
)


def container_method(t: TType, attr: str) -> TType | None:
    """Return built-in method FuncType for str, bytes, list, set, dict, or TypedDictShape."""
    if t == STR_TYPE:
        return _str_method(attr)
    if t == BYTES_TYPE:
        return _bytes_method(attr)
    if isinstance(t, ListType):
        e = t.elem
        return {
            "append": FuncType((ParamType("x", e),), NONE_TYPE),
            "extend": FuncType((ParamType("it", ListType(e)),), NONE_TYPE),
            "insert": FuncType((ParamType("i", INT_TYPE), ParamType("x", e)), NONE_TYPE),
            "remove": FuncType((ParamType("x", e),), NONE_TYPE),
            "pop": FuncType((ParamType("i", INT_TYPE, True),), e),
            "clear": FuncType((), NONE_TYPE),
            "copy": FuncType((), t),
            "index": FuncType((ParamType("x", e),), INT_TYPE),
            "count": FuncType((ParamType("x", e),), INT_TYPE),
            "sort": FuncType((), NONE_TYPE),
            "reverse": FuncType((), NONE_TYPE),
        }.get(attr)
    if isinstance(t, SetType):
        e = t.elem
        return {
            "add": FuncType((ParamType("x", e),), NONE_TYPE),
            "remove": FuncType((ParamType("x", e),), NONE_TYPE),
            "discard": FuncType((ParamType("x", e),), NONE_TYPE),
            "pop": FuncType((), e),
            "clear": FuncType((), NONE_TYPE),
            "copy": FuncType((), t),
            "union": FuncType((ParamType("other", t),), t),
            "intersection": FuncType((ParamType("other", t),), t),
        }.get(attr)
    if isinstance(t, DictType):
        k, v = t.key, t.value
        return {
            "get": FuncType((ParamType("k", k), ParamType("d", v, True)), make_union(v, NONE_TYPE)),
            "keys": FuncType((), ListType(k)),
            "values": FuncType((), ListType(v)),
            "items": FuncType((), ListType(TupleType((k, v)))),
            "pop": FuncType((ParamType("k", k), ParamType("d", v, True)), v),
            "clear": FuncType((), NONE_TYPE),
            "copy": FuncType((), t),
            "update": FuncType((ParamType("other", t),), NONE_TYPE),
        }.get(attr)
    if isinstance(t, TypedDictShape):
        val_u = make_union(*(f.type for f in t.fields)) if t.fields else UNKNOWN_TYPE
        return {
            "get": FuncType(
                (ParamType("k", STR_TYPE), ParamType("d", UNKNOWN_TYPE, True)),
                make_union(val_u, NONE_TYPE),
            ),
            "keys": FuncType((), ListType(STR_TYPE)),
            "values": FuncType((), ListType(val_u)),
            "items": FuncType((), ListType(TupleType((STR_TYPE, val_u)))),
            "copy": FuncType((), t),
        }.get(attr)
    return None


def _str_method(attr: str) -> TType | None:
    """Return built-in method FuncType for str."""
    opt_s = ParamType("s", STR_TYPE, True)
    req_s = ParamType("s", STR_TYPE)
    sep = ParamType("sep", make_union(STR_TYPE, NONE_TYPE), True)
    mx = ParamType("max", INT_TYPE, True)
    return {
        "strip": FuncType((opt_s,), STR_TYPE),
        "lstrip": FuncType((opt_s,), STR_TYPE),
        "rstrip": FuncType((opt_s,), STR_TYPE),
        "lower": FuncType((), STR_TYPE),
        "upper": FuncType((), STR_TYPE),
        "title": FuncType((), STR_TYPE),
        "split": FuncType((sep, mx), ListType(STR_TYPE)),
        "rsplit": FuncType((sep, mx), ListType(STR_TYPE)),
        "splitlines": FuncType((), ListType(STR_TYPE)),
        "join": FuncType((ParamType("items", ListType(STR_TYPE)),), STR_TYPE),
        "replace": FuncType((req_s, ParamType("new", STR_TYPE), mx), STR_TYPE),
        "startswith": FuncType((req_s,), BOOL_TYPE),
        "endswith": FuncType((req_s,), BOOL_TYPE),
        "find": FuncType((req_s,), INT_TYPE),
        "rfind": FuncType((req_s,), INT_TYPE),
        "index": FuncType((req_s,), INT_TYPE),
        "count": FuncType((req_s,), INT_TYPE),
        "encode": FuncType((), BYTES_TYPE),
        "isdigit": FuncType((), BOOL_TYPE),
        "isalpha": FuncType((), BOOL_TYPE),
        "isalnum": FuncType((), BOOL_TYPE),
        "isspace": FuncType((), BOOL_TYPE),
    }.get(attr)


def _bytes_method(attr: str) -> TType | None:
    """Return built-in method FuncType for bytes."""
    sep = ParamType("sep", make_union(BYTES_TYPE, NONE_TYPE), True)
    return {
        "decode": FuncType((), STR_TYPE),
        "strip": FuncType((), BYTES_TYPE),
        "split": FuncType((sep,), ListType(BYTES_TYPE)),
        "startswith": FuncType((ParamType("prefix", BYTES_TYPE),), BOOL_TYPE),
        "endswith": FuncType((ParamType("suffix", BYTES_TYPE),), BOOL_TYPE),
    }.get(attr)
