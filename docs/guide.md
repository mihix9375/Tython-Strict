# Tython Strict Language Guide

Tython (`.typy`) is a strict, TypeScript-inspired typed superset of Python that compiles to clean Python 3.12+ code and `.pyi` stubs.

## Core Syntax & Guarantees

* **Immutable / Typed Bindings (`const` / `let`)**
  * `const MAX = 10` (cannot be reassigned; emits `Final[int]`)
  * `let count: int = 0` (mutable within its declared type)
  * A bare assignment (`x = ...`) inside a function rebinds an existing enclosing or module-level `let` variable (emitting `nonlocal` / `global` automatically). Use `let x = ...` to declare a new local variable; `for`, `with`, `except ... as`, and `match` targets bind locally unless declared `global` / `nonlocal`.
* **Strict Primitive Separation & `unknown`**
  * `bool` is NOT assignable to `int` or `float`.
  * No implicit `Any`; unknown values must be typed as `unknown` and narrowed via `isinstance(...)` before use.
* **Structural Interfaces & Inline Dict Shapes**
  * `interface Named:` emits `typing.Protocol` with structural checking.
  * `{ "id": int, "name"?: str }` emits `typing.TypedDict` (with `NotRequired[str]`) and performs excess-property checking on literals.
* **Visibility (`private` / `public`)**
  * Class fields/methods and top-level declarations default to `public`.
  * `private` restricts class member access to `self.` and prevents cross-module `import` (`TY211`), omitting private items from `.pyi` stubs.
* **Classes, Properties & Dataclasses**
  * Inheritance verifies method/field soundness (including interface base conformance), `super()` calls, `@property` / `@<prop>.setter`, and `@dataclass(frozen=True)`.
* **Control-Flow Narrowing & Exhaustive `match` / `case`**
  * `if x is None: return` and `if isinstance(x, T):` automatically narrow subsequent code.
  * Object attributes (such as `n.v`) are not narrowed across separate reads because intervening calls, properties, or aliases could mutate them. Bind a local variable first (e.g., `const v = n.v` then `if v is not None: ...`).
  * `match` checks all tagged-union variants, `Literal`s, `bool`, and `None`, reporting `TY210` if incomplete.
* **Safe Indexing, Forbidden Dynamic Calls & Python 3.12+ Features**
  * Generic `dict[K, V]` indexing and optional `TypedDict` keys require `key in d` narrowing or `.get()`. Active `key in d` facts are cleared on `del` and on any mutating or unknown call (because an alias or callee may delete the key).
  * `eval`, `exec`, `setattr`, `getattr`, `globals`, `locals`, 3-arg `type()`, and bare `except:` are statically rejected (`TY301`/`TY302`).
  * Generators (`yield` / `yield from`), async generators, `@contextmanager` / `@asynccontextmanager`, and `Generator[Y, S, R]` are supported; crossing `yield` invalidates module-level and nonlocal narrowing facts because callers may mutate outer state while suspended.
  * Complex literals (`1.5j`), destructuring `const` / `let` (including `*rest` and nested tuples), `Enum` / `IntEnum` / `StrEnum` / `Flag` / `IntFlag` (with exhaustive `match` on non-flag enums, mixin bases like `str`/`int`, custom `__init__`, and `len`/`in`/`__members__`), `Protocol`, `Self`, `TypeAlias`, `TypeGuard` / `TypeIs`, `typing.cast`, `functools.partial`/`reduce`/`cmp_to_key`, `asyncio.gather`/`TaskGroup`/`to_thread`, `@overload` (with implementation checks), and PEP 695/696 type parameter bounds, constraints, defaults (stripped for Python 3.12 output), and `**P` (`ParamSpec`) forwarding checks are supported.
  * Narrowing supports `type(v) is T`, `callable(v)`, `v in (lit1, lit2)`, `TypeGuard`/`TypeIs`, and unparameterized `isinstance(x, A)` on generic unions; conditional walrus (`:=`) bindings in `and`/`or` or ternary expressions are treated as possibly unbound (`TY202`), f-string format-spec expressions are type-checked, `del obj[k]` validates `__delitem__`, and `with` tracks whether `__exit__` can suppress exceptions (`TY208`). `except*` enforces Python's ban on `return`/`break`/`continue`, mixing `except` with `except*`, and catching `ExceptionGroup`.
* **Runtime Boundary Protection (`@boundary`)**
  * `@boundary` generates standalone `_tython_check(...)` guards at function entry to validate untrusted Python callers at runtime.

## CLI Usage

```bash
tython check src/
tython check --format short src/
tython build src/ -o dist/ --emit-pyi
tython build src/ -o dist/ --force
tython run app.typy -- arg1
tython lsp --stdio
```

* `build` rejects colliding output filenames across inputs and refuses to overwrite existing non-Tython `.py` files unless `--force` is passed.
