# Tython Strict (`tython-strict`)

A strict TypeScript-like typed superset transpiler, static checker, and language server for Python (`*.typy` -> `*.py` / `*.pyi`), powered by a pure-Rust (`std`-only) native binary.

## Installation

```bash
pip install tython-strict
```

Target output requires Python 3.12+ with zero third-party runtime dependencies. See [`docs/guide.md`](docs/guide.md) for the language reference.

## Why Tython?

| Feature | Tython | mypy / pyright | ruff |
| --- | --- | --- | --- |
| `const` / `let` binding semantics | Enforced | - | - |
| `bool` separated from `int` | Yes (`bool` is not `int`) | `bool` is subclass of `int` | - |
| `unknown` top type & `never` bottom type | Yes (zero `Any`) | `Any` escape hatch | - |
| Structural `interface` & inline dict shapes | `{"id": int, "name"?: str}` | `Protocol` / `TypedDict` boilerplate | - |
| Module/class `private` / `public` enforcement | Enforced at check time | Naming convention only | - |
| Exhaustive tagged-union `match` / `case` | Enforced | Partial | - |
| `@boundary` runtime validation | Transpiled automatically | Static only | - |
| Native Rust compiler & built-in LSP | Single zero-dep binary | Node/Python/Rust | Rust (lint only) |

## Quickstart (`app.typy`)

```python
const APP_NAME: str = "tython-demo"

type UserShape = {"id": int, "name"?: str}
type Result = {"kind": Literal["ok"], "display": str} | {"kind": Literal["err"], "msg": str}

interface Greeter:
    def greet(self, name: str) -> str:
        ...

class Service:
    private prefix: str
    public version: int

    def __init__(self, prefix: str) -> None:
        self.prefix = prefix
        self.version = 1

    public def greet(self, name: str) -> str:
        return f"{self.prefix}, {name}!"

@boundary
def handle_user(payload: UserShape, svc: Greeter) -> Result:
    let name = payload.get("name")
    if name is None:
        return {"kind": "err", "msg": "missing name"}
    return {"kind": "ok", "display": f"#{payload['id']}: {svc.greet(name)}"}

def render(res: Result) -> str:
    match res:
        case {"kind": "ok", "display": text}:
            return text
        case {"kind": "err", "msg": msg}:
            return f"error: {msg}"

const svc = Service("Hello")
print(render(handle_user({"id": 1, "name": "Alice"}, svc)))
print(render(handle_user({"id": 2}, svc)))
```

## CLI Usage

Both `tython` and `tython-strict` native commands are installed:

```bash
# Type-check .typy files or directories
tython check src/

# Transpile .typy -> .py (and optionally .pyi stubs)
tython build src/ --out-dir dist_py --emit-pyi

# Check, transpile, and execute a .typy script
tython run app.typy -- --arg1

# Start the built-in stdio Language Server
tython lsp --stdio
```

## VS Code Extension

A zero-dependency VS Code extension (`tython-strict-vscode`) providing `.typy` syntax highlighting, diagnostics, hover types, and completions is included in [`editors/vscode/`](editors/vscode/README.md).

## License

MIT License. See [LICENSE](LICENSE).
