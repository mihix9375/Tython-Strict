//! Python C3 linearization check wrapper and base type-arg validation (`#168`, `#169`).

use std::collections::BTreeSet;

use crate::types::mro::compute_c3_mro_names;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::ClassType;

/// Validate C3 MRO linearization for `cls`, returning `Err(msg)` if inconsistent (`#168`, `#202`).
pub(crate) fn check_c3_mro(cls: &ClassType, env: &TypeEnv) -> Result<Vec<String>, String>
{
    compute_c3_mro_names(cls, env)
}

/// Reject self-refs or not-yet-defined types inside generic base class type arguments (`#169`).
pub(super) fn check_base_type_arg_defined(
    cls_name: &str, tn: &crate::syntax::ast::TypeNode, tp_set: &BTreeSet<String>,
    span: crate::syntax::token::Span, ctx: &mut crate::analysis::check_ctx::CheckContext,
)
{
    use crate::syntax::ast::TypeNode;
    match tn
    {
        TypeNode::Named { name, args, span: ns, .. } =>
        {
            let skip = matches!(name.as_str(), "int" | "float" | "str" | "bool" | "bytes" | "None" | "range" | "unknown" | "object" | "never" | "Never" | "NoReturn" | "list" | "dict" | "set" | "tuple" | "type" | "Union" | "Optional" | "Callable" | "Iterable" | "Iterator" | "Sequence" | "Mapping" | "Awaitable" | "Literal" | "Final" | "Any" | "Self")
                || tp_set.contains(name) || crate::analysis::builtins::EXCEPTION_NAMES.contains(&name.as_str());
            if !skip
            {
                let root = name.split('.').next().unwrap_or(name);
                if name == cls_name { ctx.span_error(*ns, "TY202", format!("Class '{cls_name}' referenced before definition in base class type argument")); }
                else if ctx.scopes.lookup(ctx.scope, root).is_some() && !ctx.runtime_defined.contains(root) { ctx.span_error(*ns, "TY202", format!("Type '{name}' referenced before definition in base class type argument")); }
            }
            for a in args { check_base_type_arg_defined(cls_name, a, tp_set, span, ctx); }
        }
        TypeNode::Union { members, .. } => for m in members { check_base_type_arg_defined(cls_name, m, tp_set, span, ctx); },
        TypeNode::Callable { params, ret, .. } => { for p in params { check_base_type_arg_defined(cls_name, p, tp_set, span, ctx); } check_base_type_arg_defined(cls_name, ret, tp_set, span, ctx); }
        TypeNode::DictShape { fields, .. } => for f in fields { check_base_type_arg_defined(cls_name, &f.type_node, tp_set, span, ctx); },
        _ => {}
    }
}
