//! Invariant Matrix #4b: stdlib stub hierarchy and API accuracy (`date` vs `datetime`, `PurePath` vs `Path`, IO, exceptions).

use crate::common::{err_codes, has_err, no_err, TestProject};
use tython::diagnostics::Severity;

#[test]
fn matrix_datetime_date_has_no_now()
{
    assert!(has_err("from datetime import date\nprint(date.now())\n", "TY204"));
    assert!(no_err("from datetime import date\nconst d: date = date.today()\nprint(d.isoformat())\n"));
    assert!(no_err("from datetime import datetime\nconst dt: datetime = datetime.now()\nprint(dt.timestamp())\n"));
}

#[test]
fn matrix_pathlib_purepath_has_no_read_text()
{
    assert!(has_err("from pathlib import PurePath\nconst p = PurePath(\"a/b.txt\")\nprint(p.read_text())\n", "TY204"));
    assert!(no_err("from pathlib import PurePath\nconst p = PurePath(\"a/b.txt\")\nprint(p.name, p.joinpath(\"c\").suffix)\n"));
    assert!(no_err("from pathlib import Path\nconst p = Path(\"a/b.txt\")\nprint(p.read_text(), p.exists())\n"));
}

#[test]
fn matrix_io_stringio_and_bytesio()
{
    let sio = concat!(
        "from io import StringIO\n",
        "with StringIO() as buf:\n",
        "    buf.write(\"hi\")\n",
        "    const s: str = buf.getvalue()\n",
        "    print(s)\n",
    );
    assert!(no_err(sio), "{:?}", err_codes(sio));
    assert!(has_err("from io import StringIO\nwith StringIO() as buf:\n    buf.write(b\"bad\")\n", "TY204"));

    let bio = concat!(
        "from io import BytesIO\n",
        "with BytesIO() as buf:\n",
        "    buf.write(b\"hi\")\n",
        "    const b: bytes = buf.getvalue()\n",
        "    print(b)\n",
    );
    assert!(no_err(bio), "{:?}", err_codes(bio));
    assert!(has_err("from io import BytesIO\nwith BytesIO() as buf:\n    buf.write(\"bad\")\n", "TY204"));
}

#[test]
fn matrix_stdlib_exception_inheritance()
{
    let json_ok = "import json\ndef f(e: json.JSONDecodeError) -> ValueError:\n    return e\n";
    assert!(no_err(json_ok), "{:?}", err_codes(json_ok));
    let toml_ok = "import tomllib\ndef f(e: tomllib.TOMLDecodeError) -> ValueError:\n    return e\n";
    assert!(no_err(toml_ok), "{:?}", err_codes(toml_ok));
    let sub_ok = "import subprocess\ndef f(e: subprocess.CalledProcessError) -> Exception:\n    return e\ndef g(t: subprocess.TimeoutExpired) -> Exception:\n    return t\n";
    assert!(no_err(sub_ok), "{:?}", err_codes(sub_ok));
    assert!(has_err("import subprocess\ndef f(e: subprocess.CalledProcessError) -> ValueError:\n    return e\n", "TY204"));
}

#[test]
fn matrix_qualified_stdlib_and_multimodule_typerefs()
{
    let path_q = concat!(
        "import pathlib\n",
        "const p = pathlib.Path(\"a/b.txt\")\n",
        "print(p.parent.exists())\n",
        "for child in p.iterdir():\n",
        "    print(child.name)\n",
    );
    assert!(no_err(path_q), "{:?}", err_codes(path_q));

    let io_sql_q = concat!(
        "import io, sqlite3\n",
        "with io.StringIO() as buf:\n",
        "    buf.write(\"a\")\n",
        "with sqlite3.connect(\":memory:\") as conn:\n",
        "    conn.commit()\n",
    );
    assert!(no_err(io_sql_q), "{:?}", err_codes(io_sql_q));

    let proj = TestProject::new("mat_qual_ref");
    proj.file("models.typy", concat!(
        "class A:\n",
        "    def make_b(self) -> B:\n",
        "        return B(1)\n",
        "class B:\n",
        "    val: int\n",
        "    next: B | None\n",
        "    def __init__(self, val: int) -> None:\n",
        "        self.val = val\n",
        "        self.next = None\n",
        "def make_list() -> list[B]:\n",
        "    return [B(2)]\n",
    ));
    let res = proj.check_src("app.typy", concat!(
        "import models\n",
        "def run() -> int:\n",
        "    const b = models.A().make_b()\n",
        "    const xs = models.make_list()\n",
        "    const nxt = b.next\n",
        "    if nxt is not None:\n",
        "        return nxt.val + xs[0].val\n",
        "    return b.val + xs[0].val\n",
    ));
    assert!(res.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:?}", res.diagnostics);
}
