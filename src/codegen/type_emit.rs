//! Type annotation emission and anonymous `DictShape` hoisting for Tython.

use std::collections::{BTreeSet, HashMap};

use crate::codegen::_py_repr::py_repr_literal;
use crate::codegen::_ttype_emit::{builtin_alias, emit_ttype_inner, typing_direct};
use crate::codegen::shape_collect::collect_module_shapes;
use crate::syntax::ast::{DictShapeField, ModuleNode, NodeId, TypeNode, VarKind};
use crate::types::subtyping::TypeEnv;
use crate::types::TType;

/// Normalized `(key, emitted_type, required)` field tuple for shape deduplication.
pub type ShapeField = (String, String, bool);

/// Tracks hoisted `TypedDict` shapes and required stdlib typing imports during codegen.
pub struct TypeEmitContext<'a>
{
    pub var_types: &'a HashMap<NodeId, TType>,
    pub type_env: &'a TypeEnv,
    pub needed_abc: BTreeSet<String>,
    pub needed_typing: BTreeSet<String>,
    pub needed_dataclasses: bool,
    pub shape_map: HashMap<Vec<ShapeField>, String>,
    pub shape_defs: Vec<(String, Vec<ShapeField>)>,
}

impl<'a> TypeEmitContext<'a>
{
    /// Create a new `TypeEmitContext` for a checked module.
    pub fn new(var_types: &'a HashMap<NodeId, TType>, type_env: &'a TypeEnv) -> Self
    {
        Self
        {
            var_types,
            type_env,
            needed_abc: BTreeSet::new(),
            needed_typing: BTreeSet::new(),
            needed_dataclasses: false,
            shape_map: HashMap::new(),
            shape_defs: Vec::new(),
        }
    }

    /// Pre-collect anonymous `DictShape` annotations and `@dataclass` usage across `module`.
    pub fn collect_module(&mut self, module: &ModuleNode)
    {
        self.needed_dataclasses = collect_module_shapes(module, &mut |fields| self.hoist_shape(fields));
    }

    /// Register an anonymous `DictShape` and return its deduplicated `_TythonDict_N` name.
    pub fn hoist_shape(&mut self, fields: &[DictShapeField]) -> String
    {
        let sig: Vec<ShapeField> = fields
            .iter()
            .map(|f| (f.key.clone(), self.emit_type_node(&f.type_node), f.required))
            .collect();
        if let Some(existing) = self.shape_map.get(&sig) { return existing.clone(); }
        let name = format!("_TythonDict_{}", self.shape_defs.len() + 1);
        self.needed_typing.insert("TypedDict".into());
        if sig.iter().any(|(_, _, req)| !req) { self.needed_typing.insert("NotRequired".into()); }
        self.shape_map.insert(sig.clone(), name.clone());
        self.shape_defs.push((name.clone(), sig));
        name
    }

    /// Render a `TypeNode` AST into a Python 3.12+ type annotation string.
    pub fn emit_type_node(&mut self, node: &TypeNode) -> String
    {
        match node
        {
            TypeNode::DictShape { fields, .. } => self.hoist_shape(fields),
            TypeNode::Literal { value, .. } =>
            {
                self.needed_typing.insert("Literal".into());
                format!("Literal[{}]", py_repr_literal(value))
            }
            TypeNode::Ellipsis { .. } => "...".to_string(),
            TypeNode::Union { members, .. } =>
            {
                if !members.is_empty() && members.iter().all(|m| matches!(m, TypeNode::Literal { .. }))
                {
                    self.needed_typing.insert("Literal".into());
                    let vals: Vec<String> = members.iter().filter_map(|m| match m
                    {
                        TypeNode::Literal { value, .. } => Some(py_repr_literal(value)),
                        _ => None,
                    }).collect();
                    return format!("Literal[{}]", vals.join(", "));
                }
                members.iter().map(|m| self.emit_type_node(m)).collect::<Vec<_>>().join(" | ")
            }
            TypeNode::Callable { params, ret, .. } =>
            {
                self.needed_abc.insert("Callable".into());
                let args_str = if params.len() == 1 && matches!(params[0], TypeNode::Ellipsis { .. })
                {
                    "...".to_string()
                }
                else
                {
                    let ps: Vec<String> = params.iter().map(|p| self.emit_type_node(p)).collect();
                    format!("[{}]", ps.join(", "))
                };
                format!("Callable[{args_str}, {}]", self.emit_type_node(ret))
            }
            TypeNode::Named { name, args, .. } => self.emit_named(name, args),
        }
    }

    fn emit_named(&mut self, name: &str, args: &[TypeNode]) -> String
    {
        if name == "unknown" { return "object".to_string(); }
        if matches!(name, "never" | "Never" | "typing.Never" | "NoReturn" | "typing.NoReturn")
        {
            self.needed_typing.insert("Never".into());
            return "Never".to_string();
        }
        if matches!(name, "Union" | "typing.Union")
        {
            return args.iter().map(|a| self.emit_type_node(a)).collect::<Vec<_>>().join(" | ");
        }
        if matches!(name, "Optional" | "typing.Optional") && !args.is_empty()
        {
            return format!("{} | None", self.emit_type_node(&args[0]));
        }
        let base = if let Some(t) = typing_direct(name)
        {
            self.needed_typing.insert(t.into());
            t
        }
        else { builtin_alias(name).unwrap_or(name) };
        if args.is_empty() { return base.to_string(); }
        let rendered: Vec<String> = args.iter().map(|a| self.emit_type_node(a)).collect();
        format!("{base}[{}]", rendered.join(", "))
    }

    /// Render an inferred `TType` for variable annotations, or `None` if opaque.
    pub fn emit_ttype(&mut self, t: &TType) -> Option<String>
    {
        emit_ttype_inner(self, t)
    }

    /// Compute the emitted type annotation string for a `VarDecl` statement.
    pub fn format_var_annotation(&mut self, id: NodeId, kind: VarKind, ann: Option<&TypeNode>) -> String
    {
        let t_str = if let Some(node) = ann { Some(self.emit_type_node(node)) }
        else if let Some(inferred) = self.var_types.get(&id).cloned() { self.emit_ttype(&inferred) }
        else { None };
        if kind == VarKind::Const
        {
            self.needed_typing.insert("Final".into());
            return match t_str { Some(s) => format!("Final[{s}]"), None => "Final".into() };
        }
        t_str.unwrap_or_else(|| "object".into())
    }
}

/// Render a `TypedDict` class definition from normalized `ShapeField` entries.
pub fn emit_typed_dict_lines(
    name: &str,
    type_params: &[String],
    fields: &[ShapeField],
    ctx: &mut TypeEmitContext<'_>,
) -> Vec<String>
{
    ctx.needed_typing.insert("TypedDict".into());
    let tp = if type_params.is_empty() { String::new() } else { format!("[{}]", type_params.join(", ")) };
    let mut lines = vec![format!("class {name}{tp}(TypedDict):")];
    if fields.is_empty() { lines.push("    pass".into()); return lines; }
    for (key, t_str, req) in fields
    {
        if !req
        {
            ctx.needed_typing.insert("NotRequired".into());
            lines.push(format!("    {key}: NotRequired[{t_str}]"));
        }
        else { lines.push(format!("    {key}: {t_str}")); }
    }
    lines
}
