"""Unit tests for tython.subtyping and tython.runtime."""

import pytest

from tython.runtime import RUNTIME_HELPER_NAME, check_runtime, get_standalone_runtime_source
from tython.subtyping import is_assignable, narrow_none, resolve_type
from tython.type_ops import make_union
from tython.typesys import (
    BOOL_TYPE,
    BYTES_TYPE,
    FLOAT_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    ClassType,
    DictType,
    FieldSpec,
    FuncType,
    InterfaceType,
    ListType,
    LiteralType,
    ParamType,
    SetType,
    TupleType,
    TypedDictShape,
    TypeRef,
)


def test_primitives_bool_int_separation_and_top_bottom() -> None:
    """Verify strict bool/int separation, int->float, unknown isolation, and never."""
    assert is_assignable(INT_TYPE, INT_TYPE)
    assert is_assignable(INT_TYPE, FLOAT_TYPE)
    assert not is_assignable(FLOAT_TYPE, INT_TYPE)
    assert not is_assignable(BOOL_TYPE, INT_TYPE)
    assert not is_assignable(BOOL_TYPE, FLOAT_TYPE)
    assert not is_assignable(INT_TYPE, BOOL_TYPE)
    assert is_assignable(NEVER_TYPE, INT_TYPE)
    assert is_assignable(NEVER_TYPE, UNKNOWN_TYPE)
    assert is_assignable(INT_TYPE, UNKNOWN_TYPE)
    assert is_assignable(UNKNOWN_TYPE, UNKNOWN_TYPE)
    assert not is_assignable(UNKNOWN_TYPE, INT_TYPE)
    assert not is_assignable(UNKNOWN_TYPE, STR_TYPE)
    assert is_assignable(UNKNOWN_TYPE, make_union(INT_TYPE, UNKNOWN_TYPE))


def test_literals_and_unions_and_narrow_none() -> None:
    """Verify LiteralType rules, Union assignability, and narrow_none behavior."""
    assert is_assignable(LiteralType(True), BOOL_TYPE)
    assert not is_assignable(LiteralType(True), INT_TYPE)
    assert not is_assignable(LiteralType(True), LiteralType(1))
    assert not is_assignable(ListType(LiteralType(True)), ListType(LiteralType(1)))
    assert is_assignable(LiteralType(1), INT_TYPE)
    assert is_assignable(LiteralType(1), FLOAT_TYPE)
    assert not is_assignable(LiteralType(1), BOOL_TYPE)
    assert is_assignable(LiteralType("ok"), STR_TYPE)

    int_or_none = make_union(INT_TYPE, NONE_TYPE)
    int_or_str_or_none = make_union(INT_TYPE, STR_TYPE, NONE_TYPE)
    assert is_assignable(INT_TYPE, int_or_none)
    assert is_assignable(int_or_none, int_or_str_or_none)
    assert not is_assignable(int_or_str_or_none, int_or_none)

    assert narrow_none(int_or_none, keep_none=False) == INT_TYPE
    assert narrow_none(int_or_none, keep_none=True) == NONE_TYPE
    assert narrow_none(int_or_str_or_none, keep_none=False) == make_union(INT_TYPE, STR_TYPE)
    assert narrow_none(NONE_TYPE, keep_none=False) == NEVER_TYPE
    assert narrow_none(INT_TYPE, keep_none=True) == NEVER_TYPE
    assert narrow_none(UNKNOWN_TYPE, keep_none=True) == NONE_TYPE
    assert narrow_none(UNKNOWN_TYPE, keep_none=False) == UNKNOWN_TYPE


def test_containers_and_tuples() -> None:
    """Verify mutable container invariance, empty never containers, and tuples."""
    assert not is_assignable(ListType(INT_TYPE), ListType(FLOAT_TYPE))
    assert not is_assignable(ListType(BOOL_TYPE), ListType(INT_TYPE))
    assert is_assignable(ListType(NEVER_TYPE), ListType(INT_TYPE))
    assert is_assignable(SetType(NEVER_TYPE), SetType(STR_TYPE))
    assert not is_assignable(SetType(INT_TYPE), SetType(FLOAT_TYPE))
    assert is_assignable(DictType(NEVER_TYPE, NEVER_TYPE), DictType(STR_TYPE, INT_TYPE))
    assert not is_assignable(DictType(STR_TYPE, INT_TYPE), DictType(STR_TYPE, FLOAT_TYPE))

    assert is_assignable(TupleType((INT_TYPE, STR_TYPE)), TupleType((FLOAT_TYPE, STR_TYPE)))
    assert not is_assignable(TupleType((INT_TYPE,)), TupleType((INT_TYPE, STR_TYPE)))
    assert is_assignable(TupleType((INT_TYPE, INT_TYPE)), TupleType((FLOAT_TYPE,), variadic=True))
    assert not is_assignable(TupleType((INT_TYPE,), variadic=True), TupleType((INT_TYPE, INT_TYPE)))


def test_typed_dict_shape_and_recursive_typeref() -> None:
    """Verify structural TypedDictShape subtyping and recursive TypeRef resolution."""
    dst = TypedDictShape(None, (FieldSpec("id", INT_TYPE, True), FieldSpec("tag", STR_TYPE, False)))
    exact = TypedDictShape(None, (FieldSpec("id", INT_TYPE, True),))
    extra = TypedDictShape(
        None,
        (
            FieldSpec("id", INT_TYPE, True),
            FieldSpec("tag", STR_TYPE, True),
            FieldSpec("extra", BOOL_TYPE, True),
        ),
    )
    bad_opt = TypedDictShape(
        None, (FieldSpec("id", INT_TYPE, False), FieldSpec("tag", INT_TYPE, False))
    )
    bad_opt_type = TypedDictShape(
        None, (FieldSpec("id", INT_TYPE, True), FieldSpec("tag", INT_TYPE, False))
    )
    assert is_assignable(exact, dst)
    assert is_assignable(extra, dst)
    assert not is_assignable(bad_opt, dst)
    assert not is_assignable(bad_opt_type, dst)

    node_shape = TypedDictShape(
        "Node",
        (
            FieldSpec("val", INT_TYPE, True),
            FieldSpec("next", make_union(TypeRef("Node"), NONE_TYPE)),
        ),
    )
    env = {"Node": node_shape, "Alias": TypeRef("Node")}
    assert resolve_type(TypeRef("Alias"), env) == node_shape
    assert is_assignable(TypeRef("Alias"), node_shape, env)


def test_interface_and_func_subtyping() -> None:
    """Verify InterfaceType structural matching for ClassType and FuncType variance."""
    iface = InterfaceType(
        "Greeter",
        attrs=(FieldSpec("name", STR_TYPE, True), FieldSpec("count", FLOAT_TYPE, False)),
        methods=(("greet", FuncType((ParamType("prefix", STR_TYPE),), FLOAT_TYPE)),),
    )
    good_cls = ClassType(
        "User",
        attrs=(FieldSpec("name", STR_TYPE, True), FieldSpec("count", INT_TYPE, True)),
        methods=(
            (
                "greet",
                FuncType(
                    (ParamType("self", TypeRef("User")), ParamType("prefix", STR_TYPE)),
                    INT_TYPE,
                ),
            ),
        ),
    )
    bad_cls = ClassType(
        "Broken",
        attrs=(FieldSpec("name", STR_TYPE, False),),
        methods=(("greet", FuncType((ParamType("prefix", INT_TYPE),), INT_TYPE)),),
    )
    assert is_assignable(good_cls, iface)
    assert not is_assignable(bad_cls, iface)

    src_fn = FuncType(
        (ParamType("x", FLOAT_TYPE), ParamType("y", STR_TYPE, has_default=True)), INT_TYPE
    )
    dst_fn = FuncType((ParamType("x", INT_TYPE),), FLOAT_TYPE)
    bad_fn = FuncType((ParamType("x", INT_TYPE), ParamType("y", STR_TYPE)), FLOAT_TYPE)
    assert is_assignable(src_fn, dst_fn)
    assert not is_assignable(bad_fn, dst_fn)
    assert is_assignable(BYTES_TYPE, BYTES_TYPE)


def test_runtime_checks_and_standalone_helper() -> None:
    """Verify check_runtime and standalone _tython_check execution."""
    check_runtime(42, int)
    check_runtime(42, float)
    check_runtime(True, bool)
    check_runtime(None, None)
    check_runtime([1, 2], list[int])
    check_runtime({"a": 1}, dict[str, int])
    check_runtime("yes", ("literal", "yes", "no"))
    check_runtime(True, ("literal", True))
    check_runtime(10, ("union", int, str))
    check_runtime({"id": 1, "name": "ada"}, ("shape", {"id": (int, True), "name": (str, False)}))
    check_runtime({"id": 1}, ("shape", {"id": (int, True), "name": (str, False)}))

    for bad_val, spec in [
        (True, int),
        (False, float),
        (1, ("literal", True)),
        ([1, True], list[int]),
        ({"id": 1, "name": 99}, ("shape", {"id": (int, True), "name": (str, False)})),
        ({}, ("shape", {"id": (int, True)})),
    ]:
        with pytest.raises(TypeError):
            check_runtime(bad_val, spec, "arg")

    source = get_standalone_runtime_source()
    assert f"def {RUNTIME_HELPER_NAME}(" in source
    assert "import " not in source
    ns: dict[str, object] = {}
    exec(source, ns)
    fn = ns[RUNTIME_HELPER_NAME]
    assert callable(fn)
    fn({"id": 7}, ("shape", {"id": (int, True), "tags": (list[str], False)}), "payload")
    with pytest.raises(TypeError, match="payload\\['id'\\]"):
        fn({"id": False}, ("shape", {"id": (int, True)}), "payload")
