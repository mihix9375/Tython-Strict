//! Dataclass synthesis, `frozen`, `kw_only`, `InitVar`, `replace`, hashability, and inheritance tests.

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes};

#[test]
fn test_issue_49_50_86_87_89_90_dataclass_basics()
{
    assert_ok_run("iss49", "from dataclasses import dataclass\n@dataclass\nclass A:\n    public x: int\n@dataclass\nclass B(A):\n    public y: int = 2\nconst b: B = B(10)\nprint(b.x, b.y)\n", &["10 2"]);
    assert_eq!(codes("from dataclasses import dataclass\n@dataclass(frozen=True)\nclass C:\n    public x: int\nconst c: C = C(1)\nc.x = 2\n"), vec!["TY204"]);
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass A:\n    x: int = 1\n    y: int\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass as dc\n@dataclass\nclass A:\n    x: int\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss89_90", "from dataclasses import dataclass, field\n@dataclass\nclass Base:\n    x: int\n    items: list[int] = field(default_factory=list)\nclass Sub(Base):\n    pass\nconst s: Sub = Sub(3)\nprint(s.x, len(s.items))\n", &["3 0"]);
}

#[test]
fn test_issue_131_160_167_179_181_185_dataclass_fields_and_options()
{
    assert_ok_run_no_ruff("iss131", "from dataclasses import dataclass, field\n@dataclass(kw_only=True)\nclass A:\n    x: int = 0\n    y: int\nprint(A(y=1))\n", &["A(x=0, y=1)"]);
    assert_ok_run("iss160", "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = 0\n    y: int = field(init=False)\n    def __post_init__(self) -> None:\n        self.y = self.x + 1\nprint(A(3))\n", &["A(x=3, y=4)"]);
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass A:\n    xs: list[int] = []\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass A:\n    xs: dict[str, int] = {}\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass A:\n    xs: set[int] = set()\n").contains(&"TY204".to_string()));
    assert_ok_run("iss179", "from dataclasses import dataclass, field\n@dataclass(kw_only=True)\nclass A:\n    y: int = field(kw_only=False)\n    z: int\nprint(A(1, z=3))\n", &["A(y=1, z=3)"]);
    assert!(codes("from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int | None\nprint(sorted([A(1), A(None)]))\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss181_ok", "from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int\nprint(sorted([A(2), A(1)])[0].x)\n", &["1"]);
    assert!(codes("from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = field(init=False)\nprint(A())\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss185_ok", "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = field(init=False)\n    def __post_init__(self) -> None:\n        self.x = 7\nprint(A().x)\n", &["7"]);
}

#[test]
fn test_issue_201_209_211_217_218_219_226_229_230_244()
{
    assert!(codes("from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: list[int] = field(default=[])\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass, field\n@dataclass\nclass B:\n    n: int = 0\n@dataclass\nclass A:\n    b: B = B()\n").contains(&"TY204".to_string()));
    assert_ok_run("iss209", "from dataclasses import dataclass\n@dataclass\nclass Foo:\n    v: int\ndef use(x: Foo) -> int:\n    return x.v\nlet q = Foo(1)\ndef mk() -> Foo:\n    return Foo(1)\nlet a: Foo = mk()\nprint(use(Foo(1)), use(q), a.v)\n", &["1 1 1"]);
    assert_ok_run_no_ruff("iss211", "from dataclasses import dataclass, InitVar, KW_ONLY\n@dataclass\nclass A:\n    x: int\n    scale: InitVar[int] = 2\n    _: KW_ONLY\n    y: int = 0\nprint(A(1))\n", &["A(x=1, y=0)"]);
    assert!(codes("from dataclasses import dataclass, replace\n@dataclass\nclass A:\n    x: int\nconst a: A = A(1)\nprint(replace(a, x=\"bad\"))\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass, replace\n@dataclass\nclass A:\n    x: int\nconst a: A = A(1)\nprint(replace(a, zz=1))\n").contains(&"TY204".to_string()));
    assert_ok_run("iss217_ok", "from dataclasses import dataclass, replace\n@dataclass\nclass A:\n    x: int\nconst a: A = A(1)\nprint(replace(a, x=9).x)\n", &["9"]);
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass E:\n    x: int\nprint({E(1): 1})\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass E:\n    x: int\nprint({E(1)})\n").contains(&"TY204".to_string()));
    assert_ok_run("iss218_ok", "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass E:\n    x: int\n@dataclass(unsafe_hash=True)\nclass H:\n    x: int\nprint({E(1): 2}.get(E(1)), len({H(3)}))\n", &["2 1"]);
    assert!(codes("from dataclasses import dataclass\n@dataclass(frozen=True)\nclass A:\n    x: int\n@dataclass\nclass B(A):\n    y: int = 0\n").contains(&"TY204".to_string()));
    assert!(codes("from dataclasses import dataclass\n@dataclass\nclass A:\n    x: int\n@dataclass(frozen=True)\nclass B(A):\n    y: int = 0\n").contains(&"TY204".to_string()));
    assert_ok_run("iss219_ok", "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass A:\n    x: int\n@dataclass(frozen=True)\nclass B(A):\n    y: int = 0\nprint(B(1).x)\n", &["1"]);
    assert!(err_codes("from dataclasses import dataclass, field\n@dataclass(init=False)\nclass A:\n    x: int\n    y: int = field(init=False)\n    def __init__(self) -> None:\n        self.x = 1\n        self.y = 2\nprint(A())\n").is_empty());
    assert!(err_codes("from dataclasses import dataclass\n@dataclass\nclass B:\n    x: int = 0\n    _: KW_ONLY\n    y: int\nprint(B(y=1))\n").contains(&"TY102".to_string()));
    assert!(err_codes("from dataclasses import dataclass, KW_ONLY\n@dataclass\nclass A:\n    _: KW_ONLY\n    a: int = 0\n    _2: KW_ONLY\n    b: int = 0\nprint(A())\n").contains(&"TY204".to_string()));
    assert!(err_codes("from dataclasses import dataclass, InitVar, replace\n@dataclass\nclass A:\n    a: InitVar[int]\n    b: int = 0\n    def __post_init__(self, a: int) -> None:\n        self.b += a\nprint(replace(A(1)))\n").contains(&"TY204".to_string()));
    assert!(err_codes("from dataclasses import dataclass\n@dataclass(frozen=True)\nclass A:\n    x: int\nclass B(A):\n    y: int = 0\n@dataclass\nclass C(B):\n    z: int = 0\n").contains(&"TY204".to_string()));
}
