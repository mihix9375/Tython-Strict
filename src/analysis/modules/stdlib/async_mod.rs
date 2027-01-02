//! Built-in stdlib stubs for `contextlib` (`#278`) and `asyncio` (`#286`).

use crate::analysis::modules::loader::ModuleExports;
use crate::analysis::modules::stdlib::builder::{fld, fn_t, mk_cls, p, va, StubMod};
use crate::types::typesys::{FuncType, TType};

/// Build a context manager class returned by `@contextmanager` or `@asynccontextmanager`.
pub(crate) fn gen_cm_class(elem: TType, is_async: bool) -> TType
{
    let sp = p("self", TType::Unknown, false);
    let opt_b = TType::Union(vec![TType::bool(), TType::none()]);
    let tv_f = TType::TypeVar { name: "F".into(), bound: None };
    if is_async
    {
        let mut base = mk_cls("AbstractAsyncContextManager", vec![], vec![
            ("__aenter__", fn_t(vec![sp.clone()], TType::Awaitable(Box::new(elem.clone())))),
            ("__aexit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::Awaitable(Box::new(opt_b.clone())))),
        ]);
        base.type_args.push(elem.clone());
        let mut c = mk_cls("_AsyncGeneratorContextManager", vec![], vec![
            ("__aenter__", fn_t(vec![sp.clone()], TType::Awaitable(Box::new(elem)))),
            ("__aexit__", fn_t(vec![sp, va("a", TType::Unknown)], TType::Awaitable(Box::new(opt_b)))),
        ]);
        c.bases.push("AbstractAsyncContextManager".into());
        c.base_types.push(TType::Class(base));
        TType::Class(c)
    }
    else
    {
        let mut base = mk_cls("AbstractContextManager", vec![], vec![
            ("__enter__", fn_t(vec![sp.clone()], elem.clone())),
            ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], opt_b.clone())),
        ]);
        base.type_args.push(elem.clone());
        let call_f = FuncType { params: vec![sp.clone(), p("func", tv_f.clone(), false)], ret: Box::new(tv_f), type_params: vec!["F".into()], is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() };
        let mut c = mk_cls("_GeneratorContextManager", vec![], vec![
            ("__enter__", fn_t(vec![sp.clone()], elem)),
            ("__exit__", fn_t(vec![sp, va("a", TType::Unknown)], opt_b)),
            ("__call__", call_f),
        ]);
        c.bases.push("AbstractContextManager".into());
        c.base_types.push(TType::Class(base));
        TType::Class(c)
    }
}

/// Lookup `contextlib` or `asyncio` stdlib module stub.
pub(super) fn lookup_async_stdlib(module: &str) -> Option<ModuleExports>
{
    let mut m = StubMod::new(module);
    match module
    {
        "contextlib" => build_contextlib(&mut m),
        "asyncio" => build_asyncio(&mut m),
        _ => return None,
    }
    Some(m.build())
}

fn mk_lock_methods(sp: &crate::types::typesys::ParamType, aw_bool: &TType, aw_none: &TType) -> Vec<(&'static str, FuncType)>
{
    vec![
        ("__init__", fn_t(vec![sp.clone()], TType::none())), ("acquire", fn_t(vec![sp.clone()], aw_bool.clone())),
        ("release", fn_t(vec![sp.clone()], TType::none())), ("locked", fn_t(vec![sp.clone()], TType::bool())),
        ("__aenter__", fn_t(vec![sp.clone()], aw_none.clone())), ("__aexit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], aw_none.clone())),
    ]
}

fn build_contextlib(m: &mut StubMod)
{
    let sp = p("self", TType::Unknown, false);
    let (tv_f, tv_t) = (TType::TypeVar { name: "F".into(), bound: None }, TType::TypeVar { name: "T".into(), bound: None });
    let opt_b = TType::Union(vec![TType::bool(), TType::none()]);
    m.gf("contextmanager", &["F"], vec![p("func", tv_f.clone(), false)], tv_f.clone());
    m.gf("asynccontextmanager", &["F"], vec![p("func", tv_f.clone(), false)], tv_f);
    let mut acm = mk_cls("AbstractContextManager", vec![], vec![("__enter__", fn_t(vec![sp.clone()], tv_t.clone())), ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], opt_b.clone()))]);
    acm.type_params.push("T".into()); m.cls(acm);
    let mut aacm = mk_cls("AbstractAsyncContextManager", vec![], vec![("__aenter__", fn_t(vec![sp.clone()], TType::Awaitable(Box::new(tv_t.clone())))), ("__aexit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::Awaitable(Box::new(opt_b))))]);
    aacm.type_params.push("T".into()); m.cls(aacm);
    m.cls(mk_cls("suppress", vec![], vec![("__init__", fn_t(vec![sp.clone(), va("exceptions", TType::Unknown)], TType::none())), ("__enter__", fn_t(vec![sp.clone()], TType::none())), ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::bool()))]));
    let mut nc = mk_cls("nullcontext", vec![], vec![
        ("__init__", fn_t(vec![sp.clone(), p("enter_result", tv_t.clone(), true)], TType::none())),
        ("__enter__", fn_t(vec![sp.clone()], tv_t.clone())), ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ("__aenter__", fn_t(vec![sp.clone()], TType::Awaitable(Box::new(tv_t.clone())))), ("__aexit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::Awaitable(Box::new(TType::none())))),
    ]);
    nc.type_params.push("T".into()); m.cls(nc);
    let mut cl = mk_cls("closing", vec![], vec![("__init__", fn_t(vec![sp.clone(), p("thing", tv_t.clone(), false)], TType::none())), ("__enter__", fn_t(vec![sp.clone()], tv_t)), ("__exit__", fn_t(vec![sp, va("a", TType::Unknown)], TType::none()))]);
    cl.type_params.push("T".into()); m.cls(cl);
    m.v("ExitStack", TType::Unknown); m.v("AsyncExitStack", TType::Unknown); m.v("redirect_stdout", TType::Unknown); m.v("redirect_stderr", TType::Unknown);
}

fn build_asyncio(m: &mut StubMod)
{
    let sp = p("self", TType::Unknown, false);
    let tv = TType::TypeVar { name: "T".into(), bound: None };
    let (aw_t, aw_none, aw_bool) = (TType::Awaitable(Box::new(tv.clone())), TType::Awaitable(Box::new(TType::none())), TType::Awaitable(Box::new(TType::bool())));
    let opt_f = p("timeout", TType::Union(vec![TType::float(), TType::none()]), true);
    m.gf("run", &["T"], vec![p("main", aw_t.clone(), false)], tv.clone());
    m.gf("create_task", &["T"], vec![p("coro", aw_t.clone(), false)], TType::GenericRef(Box::new(("stdlib::Task".into(), vec![tv.clone()]))));
    m.gf("shield", &["T"], vec![p("arg", aw_t.clone(), false)], aw_t.clone());
    m.gf("wait_for", &["T"], vec![p("fut", aw_t.clone(), false), p("timeout", TType::Union(vec![TType::float(), TType::none()]), false)], aw_t.clone());
    let sleep1 = fn_t(vec![p("delay", TType::float(), false)], aw_none.clone());
    let sleep2 = FuncType { params: vec![p("delay", TType::float(), false), p("result", tv.clone(), false)], ret: Box::new(aw_t.clone()), type_params: vec!["T".into()], is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() };
    let mut sleep_main = sleep1.clone(); sleep_main.overloads = vec![sleep1, sleep2]; m.symbols_insert_func("sleep", sleep_main);
    m.f("gather", vec![va("aws", TType::Unknown)], TType::Awaitable(Box::new(TType::List(Box::new(TType::Unknown)))));
    m.cls(mk_cls("Lock", vec![], mk_lock_methods(&sp, &aw_bool, &aw_none)));
    m.cls(mk_cls("Event", vec![], vec![("__init__", fn_t(vec![sp.clone()], TType::none())), ("is_set", fn_t(vec![sp.clone()], TType::bool())), ("set", fn_t(vec![sp.clone()], TType::none())), ("clear", fn_t(vec![sp.clone()], TType::none())), ("wait", fn_t(vec![sp.clone()], aw_bool.clone()))]));
    for sname in ["Semaphore", "BoundedSemaphore"]
    {
        let mut ms = mk_lock_methods(&sp, &aw_bool, &aw_none);
        ms[0] = ("__init__", fn_t(vec![sp.clone(), p("value", TType::int(), true)], TType::none()));
        m.cls(mk_cls(sname, vec![], ms));
    }
    m.cls(mk_cls("Condition", vec![], vec![
        ("__init__", fn_t(vec![sp.clone(), p("lock", TType::Unknown, true)], TType::none())),
        ("acquire", fn_t(vec![sp.clone()], aw_bool.clone())), ("release", fn_t(vec![sp.clone()], TType::none())),
        ("wait", fn_t(vec![sp.clone()], aw_bool.clone())), ("notify", fn_t(vec![sp.clone(), p("n", TType::int(), true)], TType::none())),
        ("notify_all", fn_t(vec![sp.clone()], TType::none())),
        ("__aenter__", fn_t(vec![sp.clone()], aw_none.clone())), ("__aexit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], aw_none.clone())),
    ]));
    let mut q = mk_cls("Queue", vec![], vec![
        ("__init__", fn_t(vec![sp.clone(), p("maxsize", TType::int(), true)], TType::none())),
        ("put", fn_t(vec![sp.clone(), p("item", tv.clone(), false)], aw_none.clone())), ("put_nowait", fn_t(vec![sp.clone(), p("item", tv.clone(), false)], TType::none())),
        ("get", fn_t(vec![sp.clone()], aw_t.clone())), ("get_nowait", fn_t(vec![sp.clone()], tv.clone())),
        ("empty", fn_t(vec![sp.clone()], TType::bool())), ("full", fn_t(vec![sp.clone()], TType::bool())),
        ("qsize", fn_t(vec![sp.clone()], TType::int())), ("task_done", fn_t(vec![sp.clone()], TType::none())), ("join", fn_t(vec![sp.clone()], aw_none.clone())),
    ]);
    q.type_params.push("T".into()); m.cls(q);
    for cls_n in ["Task", "Future"]
    {
        let mut fc = mk_cls(cls_n, vec![fld("_state", TType::str())], vec![("result", fn_t(vec![sp.clone()], tv.clone())), ("done", fn_t(vec![sp.clone()], TType::bool())), ("cancel", fn_t(vec![sp.clone()], TType::bool()))]);
        fc.type_params.push("T".into()); m.cls(fc);
    }
    m.cls(mk_cls("Timeout", vec![], vec![("__aenter__", fn_t(vec![sp.clone()], TType::TypeRef("Timeout".into()))), ("__aexit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], aw_none.clone()))]));
    m.f("timeout", vec![opt_f], TType::TypeRef("Timeout".into()));
    let ct_tg = FuncType { params: vec![sp.clone(), p("coro", aw_t.clone(), false)], ret: Box::new(TType::GenericRef(Box::new(("stdlib::Task".into(), vec![tv.clone()])))), type_params: vec!["T".into()], is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() };
    m.cls(mk_cls("TaskGroup", vec![], vec![("__init__", fn_t(vec![sp.clone()], TType::none())), ("create_task", ct_tg), ("__aenter__", fn_t(vec![sp.clone()], TType::Awaitable(Box::new(TType::TypeRef("TaskGroup".into()))))), ("__aexit__", fn_t(vec![sp, va("a", TType::Unknown)], aw_none))]));
    let any_fn = TType::Func(FuncType { params: vec![], ret: Box::new(tv), type_params: Vec::new(), is_async: false, any_params: true, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() });
    m.gf("to_thread", &["T"], vec![p("func", any_fn, false), va("args", TType::Unknown), crate::analysis::modules::stdlib::builder::kw("kwargs", TType::Unknown)], aw_t);
}
