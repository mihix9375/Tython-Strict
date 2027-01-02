//! Human-readable formatting for Tython static types.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{display_type_ref, is_internal_type_key, LiteralVal, Primitive, TType};

/// Format a `TType` into a concise human-readable diagnostic string.
pub fn format_type(ty: &TType) -> String
{
    format_type_inner(ty, None)
}

/// Format `(a, b)` and disambiguate distinct classes that share the same short name (`#272`).
pub fn format_type_pair(a: &TType, b: &TType, env: &TypeEnv, cur_file: &str) -> (String, String)
{
    let (mut ma, mut mb) = (HashMap::new(), HashMap::new());
    collect_class_ids(a, env, &mut BTreeSet::new(), &mut ma);
    collect_class_ids(b, env, &mut BTreeSet::new(), &mut mb);
    let conflicts: BTreeSet<String> = ma.iter()
        .filter_map(|(k, va)| mb.get(k).filter(|vb| *vb != va).map(|_| k.clone()))
        .collect();
    if conflicts.is_empty() { return (format_type(a), format_type(b)); }
    let ctx = DisambigCtx { conflicts: &conflicts, env, cur_file };
    (format_type_inner(a, Some(&ctx)), format_type_inner(b, Some(&ctx)))
}

struct DisambigCtx<'a>
{
    conflicts: &'a BTreeSet<String>,
    env: &'a TypeEnv,
    cur_file: &'a str,
}

fn collect_class_ids(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>, out: &mut HashMap<String, BTreeSet<String>>)
{
    let res = match ty
    {
        TType::TypeRef(r) =>
        {
            if !seen.insert(r.clone()) { return; }
            resolve_type(ty, env)
        }
        TType::GenericRef(b) =>
        {
            if !seen.insert(format!("{ty:?}")) { return; }
            for a in &b.1 { collect_class_ids(a, env, seen, out); }
            resolve_type(ty, env)
        }
        _ => ty.clone(),
    };
    match &res
    {
        TType::Class(c) =>
        {
            out.entry(c.name.clone()).or_default().insert(c.def_id.clone());
            for a in &c.type_args { collect_class_ids(a, env, seen, out); }
        }
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e)
        | TType::Iterator(e) | TType::AsyncIterable(e) | TType::AsyncIterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::Type(e) => collect_class_ids(e, env, seen, out),
        TType::Generator(g) => { collect_class_ids(&g.0, env, seen, out); collect_class_ids(&g.1, env, seen, out); collect_class_ids(&g.2, env, seen, out); }
        TType::AsyncGenerator(g) => { collect_class_ids(&g.0, env, seen, out); collect_class_ids(&g.1, env, seen, out); }
        TType::Dict(k, v) => { collect_class_ids(k, env, seen, out); collect_class_ids(v, env, seen, out); }
        TType::Mapping(kv) => { collect_class_ids(&kv.0, env, seen, out); collect_class_ids(&kv.1, env, seen, out); }
        TType::Tuple { elems, .. } | TType::Union(elems) => for e in elems { collect_class_ids(e, env, seen, out); },
        TType::TypedDict(s) => for f in &s.fields { collect_class_ids(&f.ty, env, seen, out); },
        TType::Func(f) => { for p in &f.params { collect_class_ids(&p.ty, env, seen, out); } collect_class_ids(&f.ret, env, seen, out); }
        _ => {}
    }
}

fn qualify_class_name(name: &str, def_id: &str, ctx: &DisambigCtx<'_>) -> String
{
    if !ctx.conflicts.contains(name) { return name.to_string(); }
    for (mk, mv) in ctx.env
    {
        if is_internal_type_key(mk) { continue; }
        if let TType::Module(m) = mv
        {
            if m.private_names.contains(name) { continue; }
            if m.types.iter().any(|(tn, tt)| tn == name && matches!(tt, TType::Class(mc) if mc.def_id == def_id))
            {
                return format!("{mk}.{name}");
            }
        }
    }
    if def_id.starts_with("builtin::") { return format!("builtins.{name}"); }
    if def_id.starts_with("stdlib::") { return format!("stdlib.{name}"); }
    if let Some((path, rest)) = def_id.rsplit_once('#')
    {
        if let Some(line) = rest.split(':').next()
        {
            let file = Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(ctx.cur_file);
            return format!("{name} ({file}:{line})");
        }
    }
    name.to_string()
}

fn format_type_inner(ty: &TType, ctx: Option<&DisambigCtx<'_>>) -> String
{
    let fmt = |t: &TType| format_type_inner(t, ctx);
    match ty
    {
        TType::Primitive(p) => match p
        {
            Primitive::Int => "int".to_string(),
            Primitive::Float => "float".to_string(),
            Primitive::Complex => "complex".to_string(),
            Primitive::Str => "str".to_string(),
            Primitive::Bool => "bool".to_string(),
            Primitive::Bytes => "bytes".to_string(),
            Primitive::None => "None".to_string(),
        },
        TType::Unknown => "unknown".to_string(),
        TType::Never => "never".to_string(),
        TType::Error => "<error>".to_string(),
        TType::Literal(v) => match v
        {
            LiteralVal::Bool(true) => "Literal[True]".to_string(),
            LiteralVal::Bool(false) => "Literal[False]".to_string(),
            LiteralVal::Int(n) => format!("Literal[{n}]"),
            LiteralVal::Str(s) => format!("Literal[{s:?}]"),
            LiteralVal::Bytes(b) => format!("Literal[b{b:?}]"),
        },
        TType::TypeVar { name, .. } => name.clone(),
        TType::TypeRef(name) =>
        {
            if name == "__Self__" { return "Self".to_string(); }
            if let Some(c) = ctx { if let TType::Class(cls) = resolve_type(ty, c.env) { return qualify_class_name(&cls.name, &cls.def_id, c); } }
            display_type_ref(name).to_string()
        }
        TType::GenericRef(b) =>
        {
            let head = if let Some(c) = ctx { if let TType::Class(cls) = resolve_type(ty, c.env) { qualify_class_name(&cls.name, &cls.def_id, c) } else { display_type_ref(&b.0).to_string() } }
            else { display_type_ref(&b.0).to_string() };
            format!("{head}[{}]", b.1.iter().map(fmt).collect::<Vec<_>>().join(", "))
        }
        TType::List(e) => format!("list[{}]", fmt(e)),
        TType::Set(e) => format!("set[{}]", fmt(e)),
        TType::Sequence(e) => format!("Sequence[{}]", fmt(e)),
        TType::Dict(k, v) => format!("dict[{}, {}]", fmt(k), fmt(v)),
        TType::Mapping(kv) => format!("Mapping[{}, {}]", fmt(&kv.0), fmt(&kv.1)),
        TType::Range => "range".to_string(),
        TType::Iterable(e) => format!("Iterable[{}]", fmt(e)),
        TType::Iterator(e) => format!("Iterator[{}]", fmt(e)),
        TType::AsyncIterable(e) => format!("AsyncIterable[{}]", fmt(e)),
        TType::AsyncIterator(e) => format!("AsyncIterator[{}]", fmt(e)),
        TType::Generator(g) => format!("Generator[{}, {}, {}]", fmt(&g.0), fmt(&g.1), fmt(&g.2)),
        TType::AsyncGenerator(g) => format!("AsyncGenerator[{}, {}]", fmt(&g.0), fmt(&g.1)),
        TType::DictView(e) => format!("DictView[{}]", fmt(e)),
        TType::Awaitable(e) => format!("Awaitable[{}]", fmt(e)),
        TType::TypeGuard(e) => format!("TypeGuard[{}]", fmt(e)),
        TType::TypeIs(e) => format!("TypeIs[{}]", fmt(e)),
        TType::Type(e) => format!("type[{}]", fmt(e)),
        TType::Tuple { elems, variadic } =>
        {
            let inner: Vec<String> = elems.iter().map(fmt).collect();
            if *variadic { format!("tuple[{}, ...]", inner.join(", ")) }
            else { format!("tuple[{}]", inner.join(", ")) }
        }
        TType::Union(members) =>
        {
            let mut parts: Vec<String> = Vec::new();
            for m in members { let s = fmt(m); if !parts.contains(&s) { parts.push(s); } }
            parts.join(" | ")
        }
        TType::TypedDict(shape) =>
        {
            if let Some(name) = &shape.name { return name.clone(); }
            let parts: Vec<String> = shape.fields.iter().map(|f|
            {
                let opt = if f.required { "" } else { "?" };
                format!("{:?}{}: {}", f.name, opt, fmt(&f.ty))
            }).collect();
            format!("{{ {} }}", parts.join(", "))
        }
        TType::Func(fn_t) =>
        {
            let ret_s = if fn_t.is_async { format!("Awaitable[{}]", fmt(&fn_t.ret)) } else { fmt(&fn_t.ret) };
            if fn_t.any_params { return format!("Callable[..., {ret_s}]"); }
            let args: Vec<String> = fn_t.params.iter().map(|p| fmt(&p.ty)).collect();
            format!("Callable[[{}], {ret_s}]", args.join(", "))
        }
        TType::Interface(i) => i.name.clone(),
        TType::Class(c) =>
        {
            let head = match ctx { Some(cx) => qualify_class_name(&c.name, &c.def_id, cx), None => c.name.clone() };
            if c.type_args.is_empty() { head } else { format!("{head}[{}]", c.type_args.iter().map(fmt).collect::<Vec<_>>().join(", ")) }
        }
        TType::Module(m) => format!("module {:?}", m.name),
        TType::Super(name) => format!("super[{}]", display_type_ref(name)),
    }
}
