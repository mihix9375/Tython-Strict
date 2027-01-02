//! Regression tests for #282 (`Enum` family) and #286 (`typing`, `functools`, `asyncio` extensions).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, has_err};

#[test]
fn issue_282_enum_family_lookup_reject_arith_and_exhaustive_match()
{
    let src = concat!(
        "from enum import Enum, Flag, IntEnum, IntFlag, StrEnum, auto\n",
        "class Color(Enum):\n    RED = 1\n    GREEN: int = 2\n",
        "class Code(IntEnum):\n    OK = 200\n",
        "class Kind(StrEnum):\n    INFO = \"info\"\n",
        "class Perm(Flag):\n    R = auto()\n    W = auto()\n",
        "class Bits(IntFlag):\n    A = 1\n    B = 2\n",
        "def label(c: Color) -> str:\n",
        "    match c:\n",
        "        case Color.RED:\n            return \"r\"\n",
        "        case Color.GREEN:\n            return \"g\"\n",
        "print(Color.RED.value, Color.RED.name, Color(1) is Color.RED, Color[\"RED\"].value)\n",
        "print(label(Color.GREEN), int(Code.OK) + 1, Kind.INFO.upper(), bool(Perm.R | Perm.W), Bits.A & Bits.B)\n",
    );
    assert_ok_run("i282_enum", src, &["1 RED True 1", "g 201 INFO True 0"]);

    let bad_arith = concat!(
        "from enum import Enum\n",
        "class Color(Enum):\n    RED: int = 1\n",
        "print(Color.RED + 1)\n",
    );
    assert!(has_err(bad_arith, "TY204"), "{:?}", codes(bad_arith));

    let non_exh = concat!(
        "from enum import Enum\n",
        "class Color(Enum):\n    RED = 1\n    BLUE = 2\n",
        "def f(c: Color) -> int:\n    match c:\n        case Color.RED:\n            return 1\n",
    );
    assert!(has_err(non_exh, "TY210"), "{:?}", codes(non_exh));
}

#[test]
fn issue_286_final_classvar_namedtuple_typeddict_annotated_newtype()
{
    let src = concat!(
        "from typing import Annotated, ClassVar, Final, NamedTuple, NewType, TypedDict\n",
        "LIMIT: Final[int] = 3\n",
        "class Counter:\n    count: ClassVar[int] = 1\n",
        "class Point(NamedTuple):\n    x: int\n    y: int = 2\n",
        "class Item(TypedDict):\n    id: int\n",
        "def read_item(x: Item) -> int:\n    return x[\"id\"]\n",
        "def take_ann(x: Annotated[int, \"size\"]) -> int:\n    return x\n",
        "UserId = NewType(\"UserId\", int)\n",
        "const px, py = Point(1)\n",
        "print(LIMIT, Counter.count, Point(1).y, px + py, Point(1)[0], read_item({\"id\": 1}), read_item(Item(id=4)), take_ann(5), UserId(9))\n",
    );
    assert_ok_run("i286_typing", src, &["3 1 2 3 1 1 4 5 9"]);

    let cv_inst = "from typing import ClassVar\nclass A:\n    count: ClassVar[int] = 1\nA().count = 2\n";
    assert!(has_err(cv_inst, "TY204"), "{:?}", codes(cv_inst));

    let nt_rev = "from typing import NewType\nUserId = NewType(\"UserId\", int)\nlet u: UserId = 1\n";
    assert!(has_err(nt_rev, "TY204"), "{:?}", codes(nt_rev));

    let td_bad = "from typing import TypedDict\nclass Item(TypedDict):\n    id: int\nconst x = Item(id=\"bad\")\n";
    assert!(has_err(td_bad, "TY204"), "{:?}", codes(td_bad));
}

#[test]
fn issue_286_legacy_typevar_list_dict_cached_property_and_asyncio()
{
    let src = concat!(
        "import asyncio\nfrom functools import cached_property\nfrom typing import Dict, List, TypeVar\n",
        "T = TypeVar(\"T\")\n",
        "def id_fn(x: T) -> T:\n    return x\n",
        "def count_map(xs: List[int]) -> Dict[str, int]:\n    return {\"n\": len(xs)}\n",
        "class Holder:\n    @cached_property\n    def v(self) -> int:\n        return 7\n",
        "async def main() -> int:\n    async with asyncio.Lock():\n        return await asyncio.sleep(0, 5)\n",
        "print(id_fn(1), count_map([1, 2]).get(\"n\", 0), Holder().v, asyncio.run(main()))\n",
    );
    assert_ok_run_no_ruff("i286_misc", src, &["1 2 7 5"]);

    let modern = concat!(
        "import asyncio\nfrom functools import cached_property\n",
        "class Holder:\n    @cached_property\n    def v(self) -> int:\n        return 7\n",
        "async def main() -> int:\n    async with asyncio.Lock():\n        return await asyncio.sleep(0, 5)\n",
        "print(Holder().v, asyncio.run(main()))\n",
    );
    assert_ok_run("i286_modern", modern, &["7 5"]);
}
