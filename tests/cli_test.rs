//! Live binary E2E tests for `tython` and `tython-strict` CLI and LSP subprocesses.

use std::fs;
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use tython::lsp::json::JsonValue;
use tython::lsp::protocol::{read_message, write_message};

const TYTHON: &str = env!("CARGO_BIN_EXE_tython");
const TYTHON_STRICT: &str = env!("CARGO_BIN_EXE_tython-strict");

struct TempDir(PathBuf);

impl TempDir
{
    fn new(tag: &str) -> Self
    {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("tython_cli_{tag}_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf
    {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).unwrap(); }
        fs::write(&p, content).unwrap();
        p
    }
}

impl Drop for TempDir
{
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn jrpc_req(id: i64, method: &str, params: JsonValue) -> JsonValue
{
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())), ("id", JsonValue::Int(id)),
        ("method", JsonValue::Str(method.into())), ("params", params),
    ])
}

#[test]
fn test_cli_help_and_invalid_args_both_binaries()
{
    for bin in [TYTHON, TYTHON_STRICT]
    {
        let top = Command::new(bin).arg("--help").output().unwrap();
        assert!(top.status.success());
        let top_out = String::from_utf8_lossy(&top.stdout);
        assert!(top_out.contains("check") && top_out.contains("build") && top_out.contains("run"));

        let lsp = Command::new(bin).args(["lsp", "--help"]).output().unwrap();
        assert!(lsp.status.success());
        assert!(String::from_utf8_lossy(&lsp.stdout).contains("--stdio"));

        let bad = Command::new(bin).arg("--nope").output().unwrap();
        assert_eq!(bad.status.code(), Some(2));
        assert!(!bad.stderr.is_empty());
    }
}

#[test]
fn test_cli_check_and_build_both_binaries()
{
    let tmp = TempDir::new("chk_bld");
    let pkg = tmp.0.join("pkg");
    let good = tmp.write("pkg/app.typy", "const LIMIT: int = 10\ndef id(x: int) -> int:\n    return x\n");
    assert!(good.is_file());

    for (idx, bin) in [TYTHON, TYTHON_STRICT].iter().enumerate()
    {
        let chk = Command::new(bin).args(["check", pkg.to_str().unwrap()]).output().unwrap();
        assert!(chk.status.success(), "{}", String::from_utf8_lossy(&chk.stderr));
        assert!(String::from_utf8_lossy(&chk.stdout).contains("Checked 1 file(s): 0 errors"));

        let dist = tmp.0.join(format!("dist_{idx}"));
        let bld = Command::new(bin)
            .args(["build", pkg.to_str().unwrap(), "-o", dist.to_str().unwrap(), "--emit-pyi"])
            .output()
            .unwrap();
        assert!(bld.status.success(), "{}", String::from_utf8_lossy(&bld.stderr));
        assert!(dist.join("app.py").is_file() && dist.join("app.pyi").is_file());
    }

    let bad = tmp.write("pkg/bad.typy", "const x: int = \"oops\"\n");
    let fail_chk = Command::new(TYTHON).args(["check", bad.to_str().unwrap()]).output().unwrap();
    assert_eq!(fail_chk.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&fail_chk.stderr).contains("TY204"));

    let fail_dist = tmp.0.join("fail_dist");
    let fail_bld = Command::new(TYTHON_STRICT)
        .args(["build", pkg.to_str().unwrap(), "-o", fail_dist.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(fail_bld.status.code(), Some(1));
    assert!(!fail_dist.exists());
}

#[test]
fn test_cli_run_multimodule_match_visibility_boundary()
{
    let tmp = TempDir::new("run_multi");
    tmp.write("pkg/__init__.typy", "");
    tmp.write("pkg/math_ops.typy", "private const FACTOR: int = 2\npublic def scale(n: int) -> int:\n    return n * FACTOR\n");
    tmp.write(
        "domain.typy",
        concat!(
            "type Ok = {\"kind\": Literal[\"ok\"], \"value\": int}\n",
            "type Err = {\"kind\": Literal[\"err\"], \"msg\": str}\n",
            "type Outcome = Ok | Err\n",
            "private def _fmt(n: int) -> str:\n    return f\"ok:{n}\"\n",
            "@boundary\npublic def render(res: Outcome) -> str:\n    match res:\n",
            "        case {\"kind\": \"ok\", \"value\": v}:\n            return _fmt(v)\n",
            "        case {\"kind\": \"err\", \"msg\": m}:\n            return f\"err:{m}\"\n",
        ),
    );
    let main_p = tmp.write(
        "main.typy",
        concat!(
            "from sys import argv\nfrom pkg.math_ops import scale\nfrom domain import render, Outcome\n",
            "@boundary\ndef make_outcome(n: int) -> Outcome:\n",
            "    if n >= 0:\n        return {\"kind\": \"ok\", \"value\": scale(n)}\n",
            "    return {\"kind\": \"err\", \"msg\": \"neg\"}\n",
            "if isinstance(argv, list) and len(argv) > 1:\n",
            "    val: int = int(argv[1])\n    print(render(make_outcome(val)))\n",
        ),
    );

    for bin in [TYTHON, TYTHON_STRICT]
    {
        let out = Command::new(bin).args(["run", main_p.to_str().unwrap(), "--", "21"]).output().unwrap();
        assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains("ok:42"));
    }

    let bad = tmp.write("bad.typy", "const n: int = \"nope\"\n");
    let bad_run = Command::new(TYTHON).args(["run", bad.to_str().unwrap()]).output().unwrap();
    assert_eq!(bad_run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad_run.stderr).contains("TY204"));
}

#[test]
fn test_cli_lsp_stdio_roundtrip()
{
    let mut child = Command::new(TYTHON)
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = BufWriter::new(child.stdin.take().unwrap());
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    write_message(&mut stdin, &jrpc_req(1, "initialize", JsonValue::obj(vec![]))).unwrap();
    let init_reply = read_message(&mut stdout).unwrap();
    assert_eq!(init_reply.get("id").and_then(JsonValue::as_i64), Some(1));

    let open_notif = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())),
        ("method", JsonValue::Str("textDocument/didOpen".into())),
        ("params", JsonValue::obj(vec![("textDocument", JsonValue::obj(vec![
            ("uri", JsonValue::Str("file:///E:/a.typy".into())),
            ("text", JsonValue::Str("const n: int = \"bad\"\n".into())),
        ]))])),
    ]);
    write_message(&mut stdin, &open_notif).unwrap();
    let diag_note = read_message(&mut stdout).unwrap();
    assert_eq!(diag_note.get("method").and_then(JsonValue::as_str), Some("textDocument/publishDiagnostics"));
    let diags = diag_note.get("params").and_then(|p| p.get("diagnostics")).and_then(JsonValue::as_array).unwrap();
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].get("code").and_then(JsonValue::as_str), Some("TY204"));

    write_message(&mut stdin, &jrpc_req(2, "shutdown", JsonValue::Null)).unwrap();
    let shut_reply = read_message(&mut stdout).unwrap();
    assert_eq!(shut_reply.get("id").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(shut_reply.get("result"), Some(&JsonValue::Null));

    let exit_notif = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::Str("2.0".into())), ("method", JsonValue::Str("exit".into())),
    ]);
    write_message(&mut stdin, &exit_notif).unwrap();
    drop(stdin);
    assert_eq!(child.wait().unwrap().code(), Some(0));
}
