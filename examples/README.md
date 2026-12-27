# Tython Examples

Runnable examples showcasing Tython Strict (`.typy`) features.

## Layout

- `01_basics.typy` — `const`/`let`, strict `bool` vs `int`, inline dict shapes, discriminated unions, exhaustive `match`/`case`, `json.loads` `unknown` narrowing, `str.encode`/`ljust`, and `dict.pop(k, None)`.
- `02_classes_generics.typy` — `private`/`public` access control, `@property` + setter, `@dataclass(frozen=True, order=True)`, structural `interface`, generic `Stack[T]`, and context managers.
- `03_service_boundary/` — Multi-module layout (`models.typy`, `service.typy`, `main.typy`) with `@boundary` runtime type enforcement for external Python callers.

## Running the Examples

```bash
# Type-check all examples
tython check examples

# Run individual examples
tython run examples/01_basics.typy
tython run examples/02_classes_generics.typy
tython run examples/03_service_boundary/main.typy

# Transpile to Python 3.12+ with .pyi stubs
tython build examples -o .tython_build/examples_dist --emit-pyi -f
```
