//! Built-in stdlib stubs for `re`, `threading`, `queue`, `sqlite3`, and `collections.abc`.

use crate::analysis::_stdlib_stubs_io::{fld, fn_t, kw, mk_cls, p, va, StubMod};
use crate::analysis::module_loader::ModuleExports;
use crate::types::typesys::TType;

/// Lookup extra stdlib module stubs (`re`, `threading`, `queue`, `sqlite3`, `collections.abc`).
pub(super) fn lookup_extra_stdlib(module: &str) -> Option<ModuleExports>
{
    let mut m = StubMod::new(module);
    match module
    {
        "re" => build_re(&mut m),
        "threading" => build_threading(&mut m),
        "queue" => build_queue(&mut m),
        "sqlite3" => build_sqlite3(&mut m),
        "collections.abc" =>
        {
            m.cs(&["Callable", "Iterable", "Iterator", "Awaitable", "Sequence", "Mapping", "MutableMapping", "AsyncIterator", "AsyncIterable", "Coroutine"], &TType::Unknown);
        }
        "datetime" => build_datetime(&mut m),
        _ => return None,
    }
    Some(m.build())
}

fn build_re(m: &mut StubMod)
{
    m.cs(&["IGNORECASE", "MULTILINE", "DOTALL"], &TType::int());
    let sp = p("self", TType::Unknown, false);
    let mc = mk_cls("Match", vec![], vec![
        ("group", fn_t(vec![sp.clone(), p("g", TType::int(), true)], TType::str())),
        ("groups", fn_t(vec![sp.clone()], TType::Tuple { elems: vec![TType::str()], variadic: true })),
        ("start", fn_t(vec![sp.clone()], TType::int())), ("end", fn_t(vec![sp.clone()], TType::int())),
    ]);
    let om = TType::Union(vec![TType::Class(mc.clone()), TType::none()]);
    let pc = mk_cls("Pattern", vec![fld("pattern", TType::str())], vec![
        ("match", fn_t(vec![sp.clone(), p("s", TType::str(), false)], om.clone())),
        ("search", fn_t(vec![sp.clone(), p("s", TType::str(), false)], om.clone())),
        ("findall", fn_t(vec![sp.clone(), p("s", TType::str(), false)], TType::List(Box::new(TType::str())))),
        ("sub", fn_t(vec![sp, p("r", TType::str(), false), p("s", TType::str(), false)], TType::str())),
    ]);
    m.cls(mc); m.cls(pc.clone()); m.f("compile", vec![p("p", TType::str(), false), p("f", TType::int(), true)], TType::Class(pc));
    let ps = &[p("p", TType::str(), false), p("s", TType::str(), false), p("f", TType::int(), true)];
    m.fs(&["match", "search", "fullmatch"], ps, &om); m.fs(&["findall", "split"], ps, &TType::List(Box::new(TType::str())));
    m.f("finditer", ps.to_vec(), TType::Iterator(Box::new(TType::Unknown)));
    m.f("sub", vec![p("p", TType::str(), false), p("r", TType::str(), false), p("s", TType::str(), false), p("c", TType::int(), true), p("f", TType::int(), true)], TType::str());
    m.f("subn", vec![p("p", TType::str(), false), p("r", TType::str(), false), p("s", TType::str(), false)], TType::Tuple { elems: vec![TType::str(), TType::int()], variadic: false });
    m.f("escape", vec![p("p", TType::str(), false)], TType::str());
}

fn build_threading(m: &mut StubMod)
{
    let sp = p("self", TType::Unknown, false);
    for lname in ["Lock", "RLock"]
    {
        m.cls(mk_cls(lname, vec![], vec![
            ("__init__", fn_t(vec![sp.clone()], TType::none())),
            ("acquire", fn_t(vec![sp.clone(), p("blocking", TType::bool(), true), p("timeout", TType::float(), true)], TType::bool())),
            ("release", fn_t(vec![sp.clone()], TType::none())),
            ("locked", fn_t(vec![sp.clone()], TType::bool())),
            ("__enter__", fn_t(vec![sp.clone()], TType::bool())),
            ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ]));
    }
    let th = mk_cls("Thread", vec![fld("name", TType::str()), fld("daemon", TType::bool()), fld("ident", TType::Union(vec![TType::int(), TType::none()]))], vec![
        ("__init__", fn_t(vec![sp.clone(), kw("kw", TType::Unknown)], TType::none())),
        ("start", fn_t(vec![sp.clone()], TType::none())),
        ("run", fn_t(vec![sp.clone()], TType::none())),
        ("join", fn_t(vec![sp.clone(), p("timeout", TType::Union(vec![TType::float(), TType::none()]), true)], TType::none())),
        ("is_alive", fn_t(vec![sp.clone()], TType::bool())),
    ]);
    let th_t = TType::Class(th.clone());
    m.cls(th);
    m.f("current_thread", vec![], th_t);
    m.cls(mk_cls("Event", vec![], vec![
        ("__init__", fn_t(vec![sp.clone()], TType::none())),
        ("is_set", fn_t(vec![sp.clone()], TType::bool())),
        ("set", fn_t(vec![sp.clone()], TType::none())),
        ("clear", fn_t(vec![sp.clone()], TType::none())),
        ("wait", fn_t(vec![sp.clone(), p("timeout", TType::Union(vec![TType::float(), TType::none()]), true)], TType::bool())),
    ]));
    let opt_f = p("timeout", TType::Union(vec![TType::float(), TType::none()]), true);
    for sname in ["Semaphore", "BoundedSemaphore"]
    {
        m.cls(mk_cls(sname, vec![], vec![
            ("__init__", fn_t(vec![sp.clone(), p("value", TType::int(), true)], TType::none())),
            ("acquire", fn_t(vec![sp.clone(), p("blocking", TType::bool(), true), opt_f.clone()], TType::bool())),
            ("release", fn_t(vec![sp.clone(), p("n", TType::int(), true)], TType::none())),
            ("__enter__", fn_t(vec![sp.clone()], TType::bool())),
            ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ]));
    }
    m.cls(mk_cls("Condition", vec![], vec![
        ("__init__", fn_t(vec![sp.clone(), p("lock", TType::Unknown, true)], TType::none())),
        ("acquire", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::bool())),
        ("release", fn_t(vec![sp.clone()], TType::none())),
        ("wait", fn_t(vec![sp.clone(), opt_f.clone()], TType::bool())),
        ("notify", fn_t(vec![sp.clone(), p("n", TType::int(), true)], TType::none())),
        ("notify_all", fn_t(vec![sp.clone()], TType::none())),
        ("__enter__", fn_t(vec![sp.clone()], TType::bool())),
        ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
    ]));
    m.cls(mk_cls("Timer", vec![fld("interval", TType::float())], vec![
        ("__init__", fn_t(vec![sp.clone(), p("interval", TType::float(), false), p("function", TType::Unknown, false), p("args", TType::Unknown, true), p("kwargs", TType::Unknown, true)], TType::none())),
        ("start", fn_t(vec![sp.clone()], TType::none())), ("cancel", fn_t(vec![sp.clone()], TType::none())),
        ("join", fn_t(vec![sp.clone(), opt_f.clone()], TType::none())), ("is_alive", fn_t(vec![sp.clone()], TType::bool())),
    ]));
    m.cls(mk_cls("Barrier", vec![fld("parties", TType::int()), fld("n_waiting", TType::int()), fld("broken", TType::bool())], vec![("__init__", fn_t(vec![sp.clone(), p("parties", TType::int(), false), p("action", TType::Unknown, true), opt_f.clone()], TType::none())), ("wait", fn_t(vec![sp.clone(), opt_f], TType::int())), ("reset", fn_t(vec![sp.clone()], TType::none())), ("abort", fn_t(vec![sp.clone()], TType::none()))]));
    m.cls(mk_cls("local", vec![], vec![("__init__", fn_t(vec![sp], TType::none()))]));
}

fn build_queue(m: &mut StubMod)
{
    let sp = p("self", TType::Unknown, false);
    let args_fld = fld("args", TType::Tuple { elems: vec![TType::Unknown], variadic: true });
    for ename in ["Empty", "Full"]
    {
        let mut ec = mk_cls(ename, vec![args_fld.clone()], vec![("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none()))]);
        ec.bases.push("Exception".into());
        m.cls(ec);
    }
    let tv = TType::TypeVar { name: "T".into(), bound: None };
    let mut qc = mk_cls("Queue", vec![], vec![
        ("__init__", fn_t(vec![sp.clone(), p("maxsize", TType::int(), true)], TType::none())),
        ("put", fn_t(vec![sp.clone(), p("item", tv.clone(), false), p("block", TType::bool(), true), p("timeout", TType::Union(vec![TType::float(), TType::none()]), true)], TType::none())),
        ("put_nowait", fn_t(vec![sp.clone(), p("item", tv.clone(), false)], TType::none())),
        ("get", fn_t(vec![sp.clone(), p("block", TType::bool(), true), p("timeout", TType::Union(vec![TType::float(), TType::none()]), true)], tv.clone())),
        ("get_nowait", fn_t(vec![sp.clone()], tv)),
        ("empty", fn_t(vec![sp.clone()], TType::bool())),
        ("full", fn_t(vec![sp.clone()], TType::bool())),
        ("qsize", fn_t(vec![sp.clone()], TType::int())),
        ("task_done", fn_t(vec![sp.clone()], TType::none())),
        ("join", fn_t(vec![sp], TType::none())),
    ]);
    qc.type_params.push("T".into());
    m.cls(qc);
}

fn build_sqlite3(m: &mut StubMod)
{
    let sp = p("self", TType::Unknown, false);
    let args_fld = fld("args", TType::Tuple { elems: vec![TType::Unknown], variadic: true });
    for ename in ["Error", "OperationalError", "IntegrityError"]
    {
        let mut ec = mk_cls(ename, vec![args_fld.clone()], vec![("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none()))]);
        ec.bases.push("Exception".into());
        m.cls(ec);
    }
    let cr = TType::TypeRef("Cursor".into());
    let cur_cls = mk_cls("Cursor", vec![fld("lastrowid", TType::Union(vec![TType::int(), TType::none()])), fld("rowcount", TType::int()), fld("description", TType::Unknown)], vec![
        ("execute", fn_t(vec![sp.clone(), p("sql", TType::str(), false), p("parameters", TType::Unknown, true)], cr.clone())),
        ("executemany", fn_t(vec![sp.clone(), p("sql", TType::str(), false), p("parameters", TType::Unknown, false)], cr.clone())),
        ("executescript", fn_t(vec![sp.clone(), p("sql", TType::str(), false)], cr)),
        ("fetchone", fn_t(vec![sp.clone()], TType::Unknown)),
        ("fetchall", fn_t(vec![sp.clone()], TType::List(Box::new(TType::Unknown)))),
        ("fetchmany", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::List(Box::new(TType::Unknown)))),
        ("close", fn_t(vec![sp.clone()], TType::none())),
        ("__iter__", fn_t(vec![sp.clone()], TType::Iterator(Box::new(TType::Unknown)))),
        ("__next__", fn_t(vec![sp.clone()], TType::Unknown)),
    ]);
    let cur_t = TType::Class(cur_cls.clone());
    m.cls(cur_cls);
    let conn_cls = mk_cls("Connection", vec![], vec![
        ("cursor", fn_t(vec![sp.clone()], cur_t.clone())),
        ("execute", fn_t(vec![sp.clone(), p("sql", TType::str(), false), p("parameters", TType::Unknown, true)], cur_t.clone())),
        ("executemany", fn_t(vec![sp.clone(), p("sql", TType::str(), false), p("parameters", TType::Unknown, false)], cur_t.clone())),
        ("executescript", fn_t(vec![sp.clone(), p("sql", TType::str(), false)], cur_t)),
        ("commit", fn_t(vec![sp.clone()], TType::none())),
        ("rollback", fn_t(vec![sp.clone()], TType::none())),
        ("close", fn_t(vec![sp.clone()], TType::none())),
        ("__enter__", fn_t(vec![sp.clone()], TType::TypeRef("Connection".into()))),
        ("__exit__", fn_t(vec![sp, va("a", TType::Unknown)], TType::none())),
    ]);
    let conn_t = TType::Class(conn_cls.clone());
    m.cls(conn_cls);
    m.f("connect", vec![p("database", TType::Unknown, false), p("timeout", TType::float(), true), kw("kw", TType::Unknown)], conn_t);
}

fn build_datetime(m: &mut StubMod)
{
    let sp = p("self", TType::Unknown, false);
    m.cls(mk_cls("timedelta", vec![fld("days", TType::int()), fld("seconds", TType::int())], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown), kw("kw", TType::Unknown)], TType::none())),
        ("total_seconds", fn_t(vec![sp.clone()], TType::float())),
    ]));
    let mut dt = mk_cls("datetime", vec![fld("year", TType::int()), fld("month", TType::int()), fld("day", TType::int())], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown), kw("kw", TType::Unknown)], TType::none())),
        ("isoformat", fn_t(vec![sp.clone()], TType::str())), ("strftime", fn_t(vec![sp.clone(), p("fmt", TType::str(), false)], TType::str())),
        ("timestamp", fn_t(vec![sp.clone()], TType::float())), ("now", fn_t(vec![p("tz", TType::Unknown, true)], TType::TypeRef("datetime".into()))),
        ("utcnow", fn_t(vec![], TType::TypeRef("datetime".into()))),
    ]);
    dt.class_methods.insert("now".into()); dt.static_methods.insert("utcnow".into());
    let mut d = dt.clone(); d.name = "date".into(); m.cls(dt); m.cls(d);
    m.cls(mk_cls("time", vec![fld("hour", TType::int()), fld("minute", TType::int())], vec![("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none()))]));
    m.cls(mk_cls("timezone", vec![], vec![("__init__", fn_t(vec![sp, va("a", TType::Unknown)], TType::none()))]));
}
