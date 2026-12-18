//! Standalone zero-import Python runtime helper for `@boundary` type checks.

/// Name of the generated runtime boundary verification helper function.
pub const RUNTIME_HELPER_NAME: &str = "_tython_check";

/// Return standalone zero-dependency Python 3.12+ source for `_tython_check`.
pub fn get_standalone_runtime_source() -> &'static str
{
    STANDALONE_RUNTIME_SOURCE
}

const STANDALONE_RUNTIME_SOURCE: &str = r#"def _tython_check(value: object, spec: object, label: str = "value") -> None:
    """Verify at runtime that value conforms to expected type spec."""
    if spec is object or spec == ("unknown",):
        return
    if spec is None or spec is type(None):
        if value is not None:
            raise TypeError(f"{label}: expected None, got {type(value).__name__}")
        return
    if spec is bool:
        if not isinstance(value, bool):
            raise TypeError(f"{label}: expected bool, got {type(value).__name__}")
        return
    if spec is int:
        if isinstance(value, bool) or not isinstance(value, int):
            raise TypeError(f"{label}: expected int, got {type(value).__name__}")
        return
    if spec is float:
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise TypeError(f"{label}: expected float, got {type(value).__name__}")
        return
    if isinstance(spec, type):
        if not isinstance(value, spec):
            raise TypeError(f"{label}: expected {spec.__name__}, got {type(value).__name__}")
        return
    if isinstance(spec, type(int | str)):
        _tython_check(value, ("union", *spec.__args__), label)
        return
    origin = getattr(spec, "__origin__", None)
    if origin is not None:
        args: tuple[object, ...] = getattr(spec, "__args__", ())
        if origin is list:
            _tython_check(value, ("list", args[0]) if args else list, label)
            return
        if origin is set:
            _tython_check(value, ("set", args[0]) if args else set, label)
            return
        if origin is dict:
            _tython_check(value, ("dict", args[0], args[1]) if len(args) == 2 else dict, label)
            return
        if origin is tuple:
            if not isinstance(value, tuple):
                raise TypeError(f"{label}: expected tuple, got {type(value).__name__}")
            if len(args) == 2 and args[1] is Ellipsis:
                for idx, item in enumerate(value):
                    _tython_check(item, args[0], f"{label}[{idx}]")
            elif not args or args == ((),):
                if value:
                    raise TypeError(f"{label}: expected empty tuple, got len {len(value)}")
            else:
                if len(value) != len(args):
                    raise TypeError(f"{label}: expected tuple of len {len(args)}, got {len(value)}")
                for idx, (item, elem_spec) in enumerate(zip(value, args, strict=True)):
                    _tython_check(item, elem_spec, f"{label}[{idx}]")
            return
    if isinstance(spec, tuple) and spec:
        tag = spec[0]
        if tag == "union":
            for member in spec[1:]:
                try:
                    _tython_check(value, member, label)
                    return
                except TypeError:
                    pass
            raise TypeError(f"{label}: value {value!r} did not match any union member")
        if tag == "literal":
            if not any(type(value) is type(lit) and value == lit for lit in spec[1:]):
                raise TypeError(f"{label}: expected literal in {spec[1:]!r}, got {value!r}")
            return
        if tag == "list":
            if not isinstance(value, list):
                raise TypeError(f"{label}: expected list, got {type(value).__name__}")
            for idx, item in enumerate(value):
                _tython_check(item, spec[1], f"{label}[{idx}]")
            return
        if tag == "set":
            if not isinstance(value, set):
                raise TypeError(f"{label}: expected set, got {type(value).__name__}")
            for idx, item in enumerate(value):
                _tython_check(item, spec[1], f"{label}[{idx}]")
            return
        if tag == "dict":
            if not isinstance(value, dict):
                raise TypeError(f"{label}: expected dict, got {type(value).__name__}")
            for k, v in value.items():
                _tython_check(k, spec[1], f"{label}<key>")
                _tython_check(v, spec[2], f"{label}[{k!r}]")
            return
        if tag == "shape" and isinstance(spec[1], dict):
            if not isinstance(value, dict):
                raise TypeError(f"{label}: expected dict, got {type(value).__name__}")
            for key, (field_spec, required) in spec[1].items():
                if key not in value:
                    if required:
                        raise TypeError(f"{label}: missing required key {key!r}")
                    continue
                _tython_check(value[key], field_spec, f"{label}[{key!r}]")
            return
    raise TypeError(f"{label}: unsupported runtime spec {spec!r}")
"#;
