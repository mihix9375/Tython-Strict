//! Integration tests for the Tython syntax lexer, type parser, and statement parser.

use tython::syntax::ast::{
    ExprKind, FStringPart, PatternKind, StmtKind, SubscriptSlice, TypeNode, VarKind,
};
use tython::syntax::{parse_source, parse_type_str};
use tython::types::LiteralVal;

#[test]
fn test_parse_type_annotations_and_errors()
{
    for prim in ["int", "str", "bool", "float", "None"]
    {
        let ty = parse_type_str(prim, "prim.typy").unwrap();
        assert!(matches!(ty, TypeNode::Named { name, args, .. } if name == prim && args.is_empty()));
    }
    let union = parse_type_str("int | str | None", "t.typy").unwrap();
    let TypeNode::Union { members, .. } = union else { panic!("expected union"); };
    assert_eq!(members.len(), 3);

    let tup = parse_type_str("tuple[int, ...]", "t.typy").unwrap();
    let TypeNode::Named { name, args, .. } = tup else { panic!("expected tuple"); };
    assert_eq!(name, "tuple");
    assert!(matches!(args[1], TypeNode::Ellipsis { .. }));

    let lit_one = parse_type_str("Literal[\"ok\"]", "t.typy").unwrap();
    assert!(matches!(lit_one, TypeNode::Literal { value: LiteralVal::Str(s), .. } if s == "ok"));

    let lit_many = parse_type_str("Literal[1, -2, True]", "t.typy").unwrap();
    let TypeNode::Union { members: lm, .. } = lit_many else { panic!("expected literal union"); };
    assert!(matches!(lm[0], TypeNode::Literal { value: LiteralVal::Int(1), .. }));
    assert!(matches!(lm[1], TypeNode::Literal { value: LiteralVal::Int(-2), .. }));
    assert!(matches!(lm[2], TypeNode::Literal { value: LiteralVal::Bool(true), .. }));

    let cb = parse_type_str("Callable[[int, str], bool]", "t.typy").unwrap();
    let TypeNode::Callable { params, ret, .. } = cb else { panic!("expected callable"); };
    assert_eq!(params.len(), 2);
    assert!(matches!(*ret, TypeNode::Named { name, .. } if name == "bool"));

    let shape = parse_type_str("{\"id\": int, \"name\"?: str}", "t.typy").unwrap();
    let TypeNode::DictShape { fields, .. } = shape else { panic!("expected dict shape"); };
    assert_eq!(fields.len(), 2);
    assert_eq!((fields[0].key.as_str(), fields[0].required), ("id", true));
    assert_eq!((fields[1].key.as_str(), fields[1].required), ("name", false));

    for bad in ["", "list[]", "A |", "{123: int}", "Literal[1.5]", "int str"]
    {
        let errs = parse_type_str(bad, "bad_type.typy").unwrap_err();
        assert_eq!(errs[0].code, "TY001", "expected TY001 for type '{bad}'");
    }
}

#[test]
fn test_var_decls_and_visibility_modifiers()
{
    let src = concat!(
        "const PI = 3.14\n",
        "const MAX: int = 10\n",
        "let count: int = 0\n",
        "let pending: str\n",
        "score: float = 1.5\n",
        "count += 3\n",
        "private const SECRET = 42\n",
        "public let open_v: int = 1\n",
        "private def hidden() -> None: pass\n",
        "private = 1\n",
        "public: int = 2\n",
    );
    let mod_ast = parse_source(src, "vars.typy").unwrap();
    assert_eq!(mod_ast.body.len(), 11);
    assert!(matches!(&mod_ast.body[0].kind, StmtKind::VarDecl { kind: VarKind::Const, type_ann: None, .. }));
    assert!(matches!(&mod_ast.body[1].kind, StmtKind::VarDecl { kind: VarKind::Const, type_ann: Some(_), .. }));
    assert!(matches!(&mod_ast.body[3].kind, StmtKind::VarDecl { kind: VarKind::Let, value: None, .. }));
    assert!(matches!(&mod_ast.body[5].kind, StmtKind::Assign { op: Some(op), .. } if op == "+="));
    assert!(matches!(&mod_ast.body[6].kind, StmtKind::VarDecl { kind: VarKind::Const, is_private: true, .. }));
    assert!(matches!(&mod_ast.body[7].kind, StmtKind::VarDecl { kind: VarKind::Let, is_private: false, .. }));
    assert!(matches!(&mod_ast.body[8].kind, StmtKind::FuncDef { name, is_private: true, .. } if name == "hidden"));
    assert!(matches!(&mod_ast.body[9].kind, StmtKind::Assign { op: None, .. }));
    assert!(matches!(&mod_ast.body[10].kind, StmtKind::VarDecl { name, is_private: false, .. } if name == "public"));

    let bad_iface = "interface Bad:\n    private x: int\n";
    let errs = parse_source(bad_iface, "bad_iface.typy").unwrap_err();
    assert_eq!(errs[0].code, "TY001");
}

#[test]
fn test_interface_class_alias_and_imports()
{
    let src = concat!(
        "import os, sys as s\n",
        "from pkg.sub import item as it\n",
        "from ..rel import *\n",
        "type Pair[T, U] = dict[T, U]\n",
        "type User = {\n    \"id\": int,\n    \"name\"?: str,\n}\n",
        "interface Repo[T]:\n    prefix?: str\n    count: int\n",
        "    def get(self, id: int) -> T | None:\n        ...\n",
        "    def clear(self) -> None: pass\n",
        "@boundary\nclass Box[T](Base):\n    label?: str\n    value: T\n",
        "    def unwrap(self) -> T:\n        return self.value\n",
    );
    let m = parse_source(src, "decls.typy").unwrap();
    assert_eq!(m.body.len(), 7);
    assert!(matches!(&m.body[0].kind, StmtKind::Import { names } if names.len() == 2));
    assert!(matches!(&m.body[1].kind, StmtKind::ImportFrom { module, level: 0, .. } if module == "pkg.sub"));
    assert!(matches!(&m.body[2].kind, StmtKind::ImportFrom { module, level: 2, .. } if module == "rel"));
    assert!(matches!(&m.body[3].kind, StmtKind::TypeAlias { name, type_params, .. } if name == "Pair" && type_params.len() == 2));
    assert!(matches!(&m.body[4].kind, StmtKind::TypeAlias { value: TypeNode::DictShape { .. }, .. }));
    let StmtKind::InterfaceDef { name, type_params, fields, methods, .. } = &m.body[5].kind else { panic!("expected interface"); };
    assert_eq!((name.as_str(), type_params.len(), fields.len(), methods.len()), ("Repo", 1, 2, 2));
    assert_eq!((fields[0].name.as_str(), fields[0].optional), ("prefix", true));
    assert_eq!((fields[1].name.as_str(), fields[1].optional), ("count", false));
    let StmtKind::ClassDef { name, type_params, bases, fields, methods, decorators, .. } = &m.body[6].kind else { panic!("expected class"); };
    assert_eq!((name.as_str(), type_params.len(), bases.len(), fields.len(), methods.len(), decorators.len()), ("Box", 1, 1, 2, 1, 1));
}

#[test]
fn test_control_flow_and_match_soft_keyword()
{
    let src = concat!(
        "if x > 0:\n    pass\nelif x == 0:\n    return 0\nelse:\n    raise ValueError()\n",
        "while cond:\n    break\n",
        "for k, v in items:\n    continue\n",
        "try:\n    work()\nexcept KeyError as err:\n    handle(err)\nfinally:\n    cleanup()\n",
        "match = 1\n",
        "match: int = 2\n",
        "match x:\n",
        "    case {\"kind\": \"ok\", \"value\": v} if v > 0:\n        return v\n",
        "    case _:\n        return 0\n",
    );
    let m = parse_source(src, "ctrl.typy").unwrap();
    assert_eq!(m.body.len(), 7);
    assert!(matches!(&m.body[0].kind, StmtKind::If { body, orelse, .. } if matches!(body[0].kind, StmtKind::Pass) && matches!(orelse[0].kind, StmtKind::If { .. })));
    assert!(matches!(&m.body[1].kind, StmtKind::While { body, .. } if matches!(body[0].kind, StmtKind::Break)));
    assert!(matches!(&m.body[2].kind, StmtKind::For { body, .. } if matches!(body[0].kind, StmtKind::Continue)));
    assert!(matches!(&m.body[3].kind, StmtKind::Try { handlers, finalbody, .. } if handlers.len() == 1 && finalbody.len() == 1));
    assert!(matches!(&m.body[4].kind, StmtKind::Assign { op: None, .. }));
    assert!(matches!(&m.body[5].kind, StmtKind::VarDecl { name, .. } if name == "match"));
    let StmtKind::Match { cases, .. } = &m.body[6].kind else { panic!("expected match"); };
    assert_eq!(cases.len(), 2);
    assert!(matches!(cases[0].pattern.kind, PatternKind::MatchMapping { .. }) && cases[0].guard.is_some());
    assert!(matches!(&cases[1].pattern.kind, PatternKind::MatchAs { pattern: None, name: None }) && cases[1].guard.is_none());
}

#[test]
fn test_fstrings_slices_comprehensions_and_syntax_errors()
{
    let src = concat!(
        "s = f\"hi {name}\"\n",
        "fmt = f\"{val:.2f}\"\n",
        "sl = a[1:5:2]\n",
        "lc = [x * 2 for x in items if x > 0]\n",
        "dc = {k: v for k, v in pairs}\n",
        "sc = {x for x in xs}\n",
        "ge = (x for x in xs)\n",
    );
    let m = parse_source(src, "exprs.typy").unwrap();
    assert_eq!(m.body.len(), 7);
    let StmtKind::Assign { value: f_expr, .. } = &m.body[0].kind else { panic!("expected assign"); };
    let ExprKind::FString { parts } = &f_expr.kind else { panic!("expected fstring"); };
    assert!(matches!(parts.as_slice(), [FStringPart::Literal(l), FStringPart::Interp { fmt_spec: None, .. }] if l == "hi "));
    let StmtKind::Assign { value: fmt_expr, .. } = &m.body[1].kind else { panic!("expected assign"); };
    assert!(matches!(&fmt_expr.kind, ExprKind::FString { parts } if matches!(&parts[0], FStringPart::Interp { fmt_spec: Some(sp), .. } if sp == ".2f")));
    assert!(matches!(&m.body[2].kind, StmtKind::Assign { value, .. } if matches!(&value.kind, ExprKind::Subscript { slice, .. } if matches!(&**slice, SubscriptSlice::Slice { lower: Some(_), upper: Some(_), step: Some(_) }))));
    assert!(matches!(&m.body[3].kind, StmtKind::Assign { value, .. } if matches!(&value.kind, ExprKind::ListComp { .. })));
    assert!(matches!(&m.body[4].kind, StmtKind::Assign { value, .. } if matches!(&value.kind, ExprKind::DictComp { .. })));
    assert!(matches!(&m.body[5].kind, StmtKind::Assign { value, .. } if matches!(&value.kind, ExprKind::SetComp { .. })));
    assert!(matches!(&m.body[6].kind, StmtKind::Assign { value, .. } if matches!(&value.kind, ExprKind::GeneratorExp { .. })));

    let bad_cases = [
        "const x: int", "let y", "if x:\ny = 1", "elif x:\n    pass", "@dec\nconst x = 1",
        "interface Bad:\n    let x = 1", "interface BadM:\n    def f(self) -> int:\n        return 1",
        "try:\n    pass", "x = ", "match x:\n    pass", "match x:\n    case:\n        pass",
        "match x: pass", "match:\n    case _:\n        pass",
    ];
    for bad in bad_cases
    {
        let errs = parse_source(bad, "bad.typy").unwrap_err();
        assert_eq!(errs[0].code, "TY001", "expected TY001 for '{bad}'");
    }
}
