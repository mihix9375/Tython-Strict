//! Binder, privacy, inheritance, decorator, `super()`, and declaration-order tests.

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, codes_named};
use tython::analysis::binder::bind_module;
use tython::analysis::module_loader::ModuleLoader;
use tython::analysis::type_subst::{collect_class_members, find_private_owner};
use tython::syntax::parse_source;
use tython::types::typesys::TType;

#[test]
fn test_bind_forward_recursive_and_duplicates()
{
    let src = concat!(
        "type NodeList = list[Node]\n",
        "interface Linkable:\n    def next_node(self) -> Node | None:\n        ...\n",
        "class Node:\n    val: int\n    next: Node | None\n",
        "    private secret: str\n",
        "    def __init__(self, val: int) -> None:\n        self.val = val\n",
        "def make() -> Node:\n    return Node(1)\ndef make() -> int:\n    return 2\n",
        "bad: MissingType = 1\ndef broken(x: MissingArg) -> None:\n    pass\n",
    );
    let mut loader = ModuleLoader::new(&[]);
    let res = bind_module(&parse_source(src, "fwd.typy").unwrap(), "fwd.typy", &mut loader, None);
    assert_eq!(res.diagnostics.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["TY101", "TY102"]);
    assert!(matches!(res.type_env.get("NodeList"), Some(TType::List(_))));
    assert!(matches!(res.type_env.get("Linkable"), Some(TType::Interface(_))));
    let node_ty = res.type_env.get("Node").unwrap();
    assert_eq!(find_private_owner(node_ty, "secret", &res.type_env).map(|(_, n)| n).as_deref(), Some("Node"));
    assert_eq!(find_private_owner(node_ty, "val", &res.type_env), None);
    let (attrs, methods) = collect_class_members(node_ty, &res.type_env);
    assert!(attrs.contains_key("val") && methods.contains_key("__init__"));
}

#[test]
fn test_class_privacy_and_interface_exclusion()
{
    let src = concat!(
        "interface HasSecret:\n    secret: int\n    def reveal(self) -> int:\n        ...\n",
        "class Vault:\n    private secret: int = 10\n    public label: str = 'v'\n",
        "    private def _read(self) -> int:\n        return self.secret\n",
        "    def reveal(self) -> int:\n        self.secret = self.secret + 1\n        return self._read()\n",
        "v: Vault = Vault()\nok: int = v.reveal()\n",
    );
    assert!(codes_named(src, "priv.typy").is_empty());
    assert_eq!(codes_named(&format!("{src}bad1: int = v.secret\n"), "p1.typy"), vec!["TY211"]);
    assert_eq!(codes_named(&format!("{src}bad2: int = v._read()\n"), "p2.typy"), vec!["TY211"]);
    assert_eq!(codes_named(&format!("{src}v.secret = 99\n"), "p3.typy"), vec!["TY211"]);
    assert_eq!(codes_named(&format!("{src}hs: HasSecret = v\n"), "p4.typy"), vec!["TY204"]);
    assert_eq!(codes_named("class Secret:\n    private def __init__(self):\n        pass\nconst s = Secret()\n", "pi.typy"), vec!["TY211"]);
}

#[test]
fn test_issue_07_08_12_13_14_15_17_18_bases_privacy_super_property()
{
    assert_eq!(codes("class A(B):\n    pass\nclass B:\n    pass\n"), vec!["TY202"]);
    assert!(!codes("class A(B):\n    pass\nclass B(A):\n    pass\n").is_empty());
    assert_eq!(codes("const X: int = 1\ntry:\n    raise ValueError(\"a\")\nexcept ValueError as X:\n    pass\n"), vec!["TY203"]);
    assert_eq!(codes("const X: int = 1\nfor X in [1]:\n    pass\n"), vec!["TY203"]);
    assert_eq!(codes("const X: int = 1\nmatch 2:\n    case X:\n        pass\n"), vec!["TY203"]);

    assert_eq!(codes("class Circle:\n    private r: int\n    def __init__(self, r: int) -> None:\n        self.r = r\ndef f(s: Circle) -> int:\n    match s:\n        case Circle(r=r):\n            return r\n    return 0\n"), vec!["TY211"]);
    assert_eq!(codes("class A:\n    def f(self, x: int) -> int:\n        return x\nclass B(A):\n    def f(self, x: str) -> str:\n        return x\n"), vec!["TY204"]);
    assert_eq!(codes("class A:\n    public x: int\n    def __init__(self) -> None:\n        self.x = 1\nclass B(A):\n    public x: str\n    def __init__(self) -> None:\n        self.x = \"a\"\n"), vec!["TY204"]);
    assert_eq!(codes("class A:\n    public def f(self) -> int:\n        return 1\nclass B(A):\n    private def f(self) -> int:\n        return 2\n"), vec!["TY211"]);

    let sup = "class A:\n    public x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\n    def tag(self) -> str:\n        return \"A\"\nclass B(A):\n    public y: int\n    def __init__(self, x: int, y: int) -> None:\n        super().__init__(x)\n        self.y = y\n    def tag(self) -> str:\n        return super().tag() + \"B\"\nconst b: B = B(3, 4)\nprint(b.x, b.y, b.tag())\n";
    assert_ok_run("iss17", sup, &["3 4 AB"]);
    let prop_ok = "class P:\n    private v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    @property\n    def val(self) -> int:\n        return self.v\n    @val.setter\n    def val(self, nv: int) -> None:\n        self.v = nv\nconst p = P(1)\np.val = 5\nconst n: int = p.val\nprint(n + 1)\n";
    assert_ok_run("iss18", prop_ok, &["6"]);
    assert_eq!(codes("class P:\n    @property\n    def val(self) -> int:\n        return 1\nP().val()\n"), vec!["TY204"]);
    assert_eq!(codes("class P:\n    @property\n    def val(self) -> int:\n        return 1\nP().val = 2\n"), vec!["TY204"]);
}

#[test]
fn test_issue_33_37_40_41_42_43_47_48_57_65_76_77_85_91()
{
    assert_eq!(codes("class A:\n    public n: int\n"), vec!["TY204"]);
    assert_eq!(codes("interface G:\n    v: int\nclass A(G):\n    pass\n"), vec!["TY204"]);
    assert_eq!(codes("def d(f: unknown) -> int:\n    return 1\n@d\ndef g() -> str:\n    return \"a\"\ng()\n"), vec!["TY204"]);
    assert_ok_run("iss37", "def d(f: unknown) -> int:\n    return 99\n@d\ndef g() -> str:\n    return \"a\"\nconst n: int = g\nprint(n)\n", &["99"]);
    assert!(!codes("class A:\n    def f() -> int:\n        return 1\n").is_empty());
    assert_eq!(codes("print(g())\ndef g() -> int:\n    return 1\n"), vec!["TY202"]);
    assert!(codes("def f() -> int:\n    return LIMIT\nprint(f())\nconst LIMIT: int = 3\n").contains(&"TY202".to_string()));
    assert_eq!(codes("const x: int = 1\ndef f() -> int:\n    print(x)\n    const x: int = 2\n    return x\n"), vec!["TY202"]);
    assert_ok_run("iss43", "class Node:\n    public v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def add(self, o: Node) -> Node:\n        return Node(self.v + o.v)\nprint(Node(1).add(Node(2)).v)\n", &["3"]);
    assert_ok_run("iss47", "const Final: int = 2\nprint(Final)\n", &["2"]);
    assert_ok_run("iss48", "def f1(*args: int) -> int:\n    return len(args)\ndef f2(**kw: int) -> int:\n    return len(kw)\ndef f3(a: int, *rest: int) -> int:\n    return a + len(rest)\nprint(f1(1, 2, 3), f2(a=1), f3(1, 2, 3))\n", &["3 1 3"]);
    assert_ok_run("iss57", "class A[T]:\n    public v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\nclass B(A[int]):\n    pass\nconst b: B = B(41)\nprint(b.v + 1)\n", &["42"]);
    assert_ok_run("iss65", "class C:\n    x: int\n    def __init__(self, flag: bool) -> None:\n        self.x = 1\n        if flag:\n            return\n        self.x = 2\nprint(C(True).x, C(False).x)\n", &["1 2"]);
    assert!(codes("class A:\n    x: int\n    def __init__(self) -> None:\n        const y: int = self.x\n        self.x = y\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    x: int\n    def __init__(self) -> None:\n        try:\n            self.x = 1\n        except Exception:\n            pass\n").contains(&"TY204".to_string()));
    assert!(codes("def a() -> int:\n    return b()\nprint(a())\ndef b() -> int:\n    return 1\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    def __init__(self) -> int:\n        return 1\nA()\n").contains(&"TY204".to_string()));
    assert_ok_run("iss91", "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n    def same(self) -> Box[T]:\n        return self\nprint(Box(4).same().v)\n", &["4"]);
}

#[test]
fn test_issue_98_99_103_104_110_112_114()
{
    assert_ok_run("iss98", "let n: int = 0\ndef f() -> int:\n    let acc: int = 0\n    for n in [1, 2]:\n        acc += n\n    return acc\nprint(f(), n)\n", &["3 0"]);
    assert_ok_run("iss99", "class Base:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\nclass Sub(Base):\n    public x: int\nprint(Sub(9).x)\n", &["9"]);
    assert_ok_run("iss103", "def get() -> int:\n    return K\nconst K: int = 42\nprint(get())\n", &["42"]);
    assert!(codes("class A:\n    @staticmethod\n    def m() -> None:\n        super()\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    def m(self) -> int:\n        return 1\nclass B(A):\n    m: int\n    def __init__(self) -> None:\n        self.m = 2\n").contains(&"TY204".to_string()));
    let d112 = "from typing import Callable\ndef wrap[S](fn: Callable[[S, int], int]) -> Callable[[S, int], str]:\n    def inner(self: S, x: int) -> str:\n        return str(fn(self, x))\n    return inner\nclass C:\n    @wrap\n    def m(self, x: int) -> int:\n        return x\nconst s: str = C().m(5)\nprint(s)\n";
    assert_ok_run_no_ruff("iss112", d112, &["5"]);
    assert!(codes("class C:\n    break\n").contains(&"TY204".to_string()));
}
