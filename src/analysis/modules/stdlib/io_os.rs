//! Built-in stdlib stubs for OS, I/O, pathlib, JSON, tomllib, csv, sys, and subprocess.

use crate::analysis::modules::loader::ModuleExports;
use crate::analysis::modules::stdlib::builder::{binary_io_named, file_io_class, fld, fn_t, kw, mk_cls, mk_exc, p, text_io_named, va, StubMod};
use crate::types::typesys::TType;

/// Lookup I/O, OS, and system stdlib modules.
pub(super) fn lookup_io_stdlib(module: &str) -> Option<ModuleExports>
{
    let opt_s = TType::Union(vec![TType::str(), TType::none()]);
    let ls = TType::List(Box::new(TType::str()));
    let sp = p("self", TType::Unknown, false);
    let mut m = StubMod::new(module);
    match module
    {
        "os.path" =>
        {
            m.c("sep", TType::str()); m.f("join", vec![va("paths", TType::str())], TType::str());
            let ps = &[p("path", TType::str(), false)];
            m.fs(&["exists", "isfile", "isdir", "isabs", "islink"], ps, &TType::bool());
            m.fs(&["abspath", "realpath", "basename", "dirname", "normpath", "expanduser"], ps, &TType::str());
            m.fs(&["split", "splitext"], ps, &TType::Tuple { elems: vec![TType::str(), TType::str()], variadic: false });
            m.f("getsize", ps.to_vec(), TType::int());
        }
        "os" =>
        {
            if let Some(sub) = lookup_io_stdlib("os.path") { m.sub("path", sub); }
            m.cs(&["name", "sep", "linesep"], &TType::str());
            m.c("environ", TType::Dict(Box::new(TType::str()), Box::new(TType::str())));
            m.f("getcwd", vec![], TType::str()); m.f("chdir", vec![p("path", TType::str(), false)], TType::none());
            m.f("listdir", vec![p("path", TType::str(), true)], ls.clone());
            m.f("makedirs", vec![p("name", TType::str(), false), p("exist_ok", TType::bool(), true)], TType::none());
            m.fs(&["mkdir", "remove", "unlink", "rmdir"], &[p("path", TType::str(), false)], &TType::none());
            m.f("rename", vec![p("src", TType::str(), false), p("dst", TType::str(), false)], TType::none());
            m.f("getenv", vec![p("key", TType::str(), false), p("default", opt_s.clone(), true)], opt_s);
            m.f("getpid", vec![], TType::int()); m.f("cpu_count", vec![], TType::Union(vec![TType::int(), TType::none()]));
            m.f("urandom", vec![p("size", TType::int(), false)], TType::bytes());
            m.v("walk", TType::Iterator(Box::new(TType::Tuple { elems: vec![TType::str(), ls.clone(), ls], variadic: false })));
        }
        "sys" =>
        {
            m.cs(&["argv", "path"], &ls); m.cs(&["version", "platform", "executable"], &TType::str());
            m.c("maxsize", TType::int()); m.cs(&["stdin", "stdout", "stderr"], &TType::Class(file_io_class()));
            m.f("exit", vec![p("code", TType::Unknown, true)], TType::Never);
            m.f("getsizeof", vec![p("obj", TType::Unknown, false)], TType::int());
        }
        "io" =>
        {
            m.cls(file_io_class());
            let mut sio = text_io_named("StringIO");
            sio.methods.push(("getvalue".to_string(), fn_t(vec![p("self", TType::TypeRef("StringIO".into()), false)], TType::str())));
            m.cls(sio);
            m.cls(binary_io_named("BufferedReader"));
            m.cls(binary_io_named("BufferedWriter"));
            let io_r = TType::TypeRef("IOBase".into());
            let io_sp = p("self", io_r.clone(), false);
            m.cls(mk_cls("IOBase", vec![fld("closed", TType::bool())], vec![
                ("close", fn_t(vec![io_sp.clone()], TType::none())), ("flush", fn_t(vec![io_sp.clone()], TType::none())),
                ("readable", fn_t(vec![io_sp.clone()], TType::bool())), ("writable", fn_t(vec![io_sp.clone()], TType::bool())),
                ("seekable", fn_t(vec![io_sp.clone()], TType::bool())),
                ("__enter__", fn_t(vec![io_sp.clone()], io_r)), ("__exit__", fn_t(vec![io_sp, va("a", TType::Unknown)], TType::none())),
            ]));
            let bio_r = TType::TypeRef("BytesIO".into());
            let bio_sp = p("self", bio_r.clone(), false);
            m.cls(mk_cls("BytesIO", vec![fld("closed", TType::bool())], vec![
                ("__init__", fn_t(vec![bio_sp.clone(), p("init", TType::bytes(), true)], TType::none())),
                ("read", fn_t(vec![bio_sp.clone(), p("n", TType::int(), true)], TType::bytes())),
                ("write", fn_t(vec![bio_sp.clone(), p("b", TType::bytes(), false)], TType::int())),
                ("getvalue", fn_t(vec![bio_sp.clone()], TType::bytes())), ("close", fn_t(vec![bio_sp.clone()], TType::none())),
                ("__enter__", fn_t(vec![bio_sp.clone()], bio_r)), ("__exit__", fn_t(vec![bio_sp, va("a", TType::Unknown)], TType::none())),
            ]));
        }
        "pathlib" => build_pathlib(&mut m),
        "json" =>
        {
            if let Some(sub) = lookup_io_stdlib("json.decoder") { m.sub("decoder", sub); }
            m.f("loads", vec![p("s", TType::Union(vec![TType::str(), TType::bytes()]), false)], TType::Unknown);
            m.f("dumps", vec![p("obj", TType::Unknown, false), kw("kw", TType::Unknown)], TType::str());
            m.f("load", vec![p("fp", TType::Unknown, false)], TType::Unknown);
            m.f("dump", vec![p("obj", TType::Unknown, false), p("fp", TType::Unknown, false), kw("kw", TType::Unknown)], TType::none());
            m.cls(mk_exc("JSONDecodeError", "ValueError", vec![fld("msg", TType::str())]));
        }
        "json.decoder" =>
        {
            m.cls(mk_exc("JSONDecodeError", "ValueError", vec![fld("msg", TType::str())]));
            m.cls(mk_cls("JSONDecoder", vec![], vec![
                ("__init__", fn_t(vec![sp.clone(), kw("kw", TType::Unknown)], TType::none())),
                ("decode", fn_t(vec![sp.clone(), p("s", TType::str(), false)], TType::Unknown)),
                ("raw_decode", fn_t(vec![sp, p("s", TType::str(), false), p("idx", TType::int(), true)], TType::Tuple { elems: vec![TType::Unknown, TType::int()], variadic: false })),
            ]));
            m.v("scanstring", TType::Tuple { elems: vec![TType::str(), TType::int()], variadic: false });
        }
        "tomllib" =>
        {
            let res_d = TType::Dict(Box::new(TType::str()), Box::new(TType::Unknown));
            m.f("loads", vec![p("s", TType::str(), false)], res_d.clone());
            m.f("load", vec![p("fp", TType::Unknown, false)], res_d);
            m.cls(mk_exc("TOMLDecodeError", "ValueError", vec![fld("msg", TType::str())]));
        }
        "csv" => m.vs(&["reader", "writer", "DictReader", "DictWriter"], &TType::Unknown),
        "subprocess" =>
        {
            m.cs(&["PIPE", "STDOUT", "DEVNULL"], &TType::int());
            let cp = mk_cls("CompletedProcess", vec![fld("returncode", TType::int()), fld("stdout", TType::Unknown), fld("stderr", TType::Unknown)], vec![]);
            m.cls(cp.clone()); m.f("run", vec![p("args", TType::Unknown, false), kw("kw", TType::Unknown)], TType::Class(cp));
            m.v("check_output", TType::Unknown); m.vs(&["check_call", "call"], &TType::int());
            m.cls(mk_cls("Popen", vec![], vec![("__init__", fn_t(vec![sp, va("a", TType::Unknown), kw("kw", TType::Unknown)], TType::none()))]));
            m.cls(mk_exc("CalledProcessError", "Exception", vec![fld("returncode", TType::int())]));
            m.cls(mk_exc("TimeoutExpired", "Exception", vec![fld("timeout", TType::float())]));
        }
        _ => return None,
    }
    Some(m.build())
}

fn build_pathlib(m: &mut StubMod)
{
    let pure_r = TType::TypeRef("PurePath".into());
    let pure_sp = p("self", pure_r.clone(), false);
    m.cls(mk_cls("PurePath", vec![
        fld("name", TType::str()), fld("stem", TType::str()), fld("suffix", TType::str()),
        fld("parent", pure_r.clone()), fld("parts", TType::Tuple { elems: vec![TType::str()], variadic: true }),
    ], vec![
        ("__init__", fn_t(vec![pure_sp.clone(), va("a", TType::str())], TType::none())),
        ("joinpath", fn_t(vec![pure_sp, va("other", TType::str())], pure_r)),
    ]));
    let pr = TType::TypeRef("Path".into()); let sp = p("self", pr.clone(), false);
    m.cls(mk_cls("Path", vec![
        fld("name", TType::str()), fld("stem", TType::str()), fld("suffix", TType::str()),
        fld("parent", pr.clone()), fld("parts", TType::Tuple { elems: vec![TType::str()], variadic: true }),
    ], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::str())], TType::none())),
        ("exists", fn_t(vec![sp.clone()], TType::bool())), ("is_file", fn_t(vec![sp.clone()], TType::bool())),
        ("is_dir", fn_t(vec![sp.clone()], TType::bool())), ("read_text", fn_t(vec![sp.clone()], TType::str())),
        ("write_text", fn_t(vec![sp.clone(), p("d", TType::str(), false)], TType::int())),
        ("read_bytes", fn_t(vec![sp.clone()], TType::bytes())), ("write_bytes", fn_t(vec![sp.clone(), p("d", TType::bytes(), false)], TType::int())),
        ("mkdir", fn_t(vec![sp.clone(), p("parents", TType::bool(), true), p("exist_ok", TType::bool(), true)], TType::none())),
        ("unlink", fn_t(vec![sp.clone()], TType::none())), ("resolve", fn_t(vec![sp.clone()], pr.clone())),
        ("joinpath", fn_t(vec![sp.clone(), va("other", TType::str())], pr.clone())),
        ("iterdir", fn_t(vec![sp.clone()], TType::Iterator(Box::new(pr.clone())))),
        ("glob", fn_t(vec![sp, p("pat", TType::str(), false)], TType::Iterator(Box::new(pr.clone())))),
        ("cwd", fn_t(vec![], pr.clone())), ("home", fn_t(vec![], pr)),
    ]));
}
