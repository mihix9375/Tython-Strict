//! Invariant Matrix #3: C3 MRO, VisitedSet backtrack, subst shadowing, protocols, `int | unknown`, ordering, and intentional specs.

use std::collections::{BTreeSet, HashMap};

use crate::common::{assert_ok_run, err_codes, has_err, no_err};
use tython::types::mro::compute_c3_mro_names;
use tython::types::subst::substitute_type_vars;
use tython::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, ParamType, TType, TypedDictShape,
};
use tython::types::is_assignable;

fn bare_cls(name: &str, bases: &[&str]) -> ClassType
{
    ClassType
    {
        def_id: name.into(), name: name.into(), attrs: vec![], methods: vec![],
        bases: bases.iter().map(|s| s.to_string()).collect(),
        base_types: vec![], type_params: vec![], private_methods: BTreeSet::new(),
        properties: vec![], static_methods: BTreeSet::new(), class_methods: BTreeSet::new(),
        is_frozen: false, type_args: vec![], is_dataclass: false, is_ordered: false,
        match_args: None, unsafe_hash: false, dc_eq: true, abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(),
        tp_defaults: vec![], tp_bounds: vec![], enum_members: None, is_enum_flag: false, is_newtype: false,
    }
}

#[test]
fn matrix_c3_diamond_and_inconsistent_mro()
{
    let mut env = HashMap::new();
    env.insert("A".into(), TType::Class(bare_cls("A", &[])));
    env.insert("B".into(), TType::Class(bare_cls("B", &["A"])));
    env.insert("C".into(), TType::Class(bare_cls("C", &["A"])));
    let d = bare_cls("D", &["B", "C"]);
    let order = compute_c3_mro_names(&d, &env).unwrap();
    assert_eq!(order, vec!["D", "B", "C", "A", "object"]);

    let e = bare_cls("E", &["A", "B"]);
    assert!(compute_c3_mro_names(&e, &env).is_err());

    // End-to-end inconsistent diamond subclass rejected with TY204
    let bad = "class O:\n    pass\nclass A(O):\n    pass\nclass B(A):\n    pass\nclass Bad(A, B):\n    pass\n";
    assert!(has_err(bad, "TY204"));
}

#[test]
fn matrix_visited_set_backtracks_across_union()
{
    let mut env = HashMap::new();
    let rec_a = TType::TypedDict(TypedDictShape
    {
        name: Some("RecA".into()),
        fields: vec![FieldSpec::new("next", make_union(vec![TType::TypeRef("RecA".into()), TType::none()]), true, false)],
    });
    let rec_b = TType::TypedDict(TypedDictShape
    {
        name: Some("RecB".into()),
        fields: vec![FieldSpec::new("next", make_union(vec![TType::TypeRef("RecB".into()), TType::none()]), true, false)],
    });
    env.insert("RecA".into(), rec_a.clone());
    env.insert("RecB".into(), rec_b.clone());

    let union_target = make_union(vec![rec_b.clone(), TType::int()]);
    assert!(is_assignable(&rec_a, &union_target, &env));
    assert!(is_assignable(&TType::int(), &union_target, &env));
    assert!(!is_assignable(&TType::str(), &union_target, &env));
}

#[test]
fn matrix_subst_func_shadows_local_type_params()
{
    let t_var = TType::TypeVar { name: "T".into(), bound: None };
    let u_var = TType::TypeVar { name: "U".into(), bound: None };
    let inner = FuncType
    {
        params: vec![ParamType::new("x", t_var.clone(), false), ParamType::new("y", u_var.clone(), false)],
        ret: Box::new(t_var),
        type_params: vec!["T".into()],
        is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: vec![],
        overloads: vec![], param_spec: None, tp_bounds: vec![],
    };
    let map = HashMap::from([("T".to_string(), TType::int()), ("U".to_string(), TType::str())]);
    let TType::Func(out) = substitute_type_vars(&TType::Func(inner), &map) else { panic!("expected Func"); };
    assert!(matches!(&out.params[0].ty, TType::TypeVar { name, .. } if name == "T"));
    assert_eq!(out.params[1].ty, TType::str());
    assert!(matches!(out.ret.as_ref(), TType::TypeVar { name, .. } if name == "T"));
}

#[test]
fn matrix_protocols_iterable_sequence_mapping()
{
    let src = concat!(
        "from collections.abc import Iterable, Sequence, Mapping\n",
        "def f_it(xs: Iterable[int]) -> int:\n    return sum(xs)\n",
        "def f_seq(xs: Sequence[int]) -> int:\n    return xs[0] + len(xs)\n",
        "def f_map(m: Mapping[str, int]) -> int:\n    return m.get(\"a\", 0)\n",
        "print(f_it([1, 2]), f_it((3, 4)), f_it(range(3)), f_seq([5]), f_seq((6, 7)), f_map({\"a\": 8}))\n",
    );
    assert_ok_run("mat_proto", src, &["3 7 3 6 8 8"]);
    assert!(has_err("from collections.abc import Sequence\ndef f(xs: Sequence[int]) -> None:\n    pass\nf({1, 2})\n", "TY204"));
    assert!(has_err("from collections.abc import Mapping\ndef f(m: Mapping[str, int]) -> None:\n    pass\nf([1])\n", "TY204"));
}

#[test]
fn matrix_int_or_unknown_ty205_across_guards()
{
    let cases = [
        ("add", "def f(x: int | unknown) -> int:\n    return x + 1\n"),
        ("attr", "def f(x: int | unknown) -> int:\n    return x.bit_length()\n"),
        ("sub", "def f(x: list[int] | unknown) -> int:\n    return x[0]\n"),
        ("call", "def f(x: int | unknown) -> int:\n    return x()\n"),
        ("len", "def f(x: str | unknown) -> int:\n    return len(x)\n"),
        ("neg", "def f(x: int | unknown) -> int:\n    return -x\n"),
    ];
    for (name, src) in cases
    {
        assert!(has_err(src, "TY205"), "{name} expected TY205, got {:?}", err_codes(src));
    }
    let ok = "def f(x: int | unknown) -> int:\n    if isinstance(x, int):\n        return x + 1\n    return 0\n";
    assert!(no_err(ok), "{:?}", err_codes(ok));
}

#[test]
fn matrix_lt_only_rejects_le_ge_and_intentional_specs()
{
    let lt_only = concat!(
        "class V:\n    n: int\n    def __init__(self, n: int) -> None:\n        self.n = n\n",
        "    def __lt__(self, o: V) -> bool:\n        return self.n < o.n\n",
    );
    assert!(no_err(&format!("{lt_only}const b: bool = V(1) < V(2)\n")));
    assert!(has_err(&format!("{lt_only}const b: bool = V(1) <= V(2)\n"), "TY204"));
    assert!(has_err(&format!("{lt_only}const b: bool = V(1) >= V(2)\n"), "TY204"));

    // Intentional #127: max(True, 2) allowed via is_orderable_numeric
    assert_ok_run("mat_127", "print(max(True, 2))\n", &["2"]);
    // Intentional #30: isinstance(x, float) alone does not eliminate int
    assert!(has_err("def f(x: float | str) -> str:\n    if isinstance(x, float):\n        return \"f\"\n    return x.upper()\n", "TY206")
        || !err_codes("def f(x: float | str) -> str:\n    if isinstance(x, float):\n        return \"f\"\n    return x.upper()\n").is_empty());
    // Intentional #100: for loop reassigning narrowed int stays int
    assert_ok_run("mat_100", "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    for i in [1, 2]:\n        x = i\n    return x\nprint(f(5))\n", &["2"]);
    // Intentional: bool inherits int methods (bit_length)
    assert_ok_run("mat_bool_int_m", "print(True.bit_length())\n", &["1"]);
}
