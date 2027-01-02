//! Type annotation emission and anonymous `DictShape` hoisting for Tython.

use std::collections::{BTreeSet, HashMap};

use crate::codegen::_collision::{collect_in_scope_names, collect_user_collisions};
use crate::codegen::_py_repr::py_repr_literal;
use crate::codegen::_ttype_emit::{abc_direct, builtin_alias, emit_ttype_inner, typing_direct};
use crate::codegen::shape_collect::collect_module_shapes;
use crate::syntax::ast::{DictShapeField, ModuleNode, NodeId, TypeNode, VarKind};
use crate::types::subtyping::TypeEnv;
use crate::types::TType;

pub use crate::codegen::_td_quote::emit_typed_dict_lines;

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
    pub collisions: BTreeSet<String>,
    pub is_stub: bool,
    pub shape_map: HashMap<Vec<ShapeField>, String>,
    pub shape_defs: Vec<(String, Vec<ShapeField>)>,
    pub in_scope_names: BTreeSet<String>, pub has_star_import: bool,
    pub scope_tracked: bool, pub active_type_params: Vec<String>,
}

impl<'a> TypeEmitContext<'a>
{
    /// Create a new `TypeEmitContext` for a checked module.
    pub fn new(var_types: &'a HashMap<NodeId, TType>, type_env: &'a TypeEnv) -> Self
    {
        Self
        {
            var_types, type_env, needed_abc: BTreeSet::new(), needed_typing: BTreeSet::new(),
            needed_dataclasses: false, collisions: BTreeSet::new(), is_stub: false,
            shape_map: HashMap::new(), shape_defs: Vec::new(),
            in_scope_names: BTreeSet::new(), has_star_import: false, scope_tracked: false, active_type_params: Vec::new(),
        }
    }

    /// Return the emitted identifier for a `typing` symbol (aliased on collision, #47).
    pub fn typing_sym(&self, sym: &str) -> String
    {
        if self.collisions.contains(sym) { format!("_tython_{sym}") } else { sym.to_string() }
    }

    /// Return the emitted identifier for a `collections.abc` symbol (aliased on collision, #47).
    pub fn abc_sym(&self, sym: &str) -> String
    {
        if self.collisions.contains(sym) { format!("_tython_{sym}") } else { sym.to_string() }
    }

    /// Return the emitted identifier for `dataclasses.dataclass` (aliased on collision, #47).
    pub fn dataclass_sym(&self) -> String
    {
        if self.collisions.contains("dataclass") { "_tython_dataclass".into() }
        else { "dataclass".into() }
    }

    /// Pre-collect collisions, anonymous `DictShape` annotations, and `@dataclass` usage.
    pub fn collect_module(&mut self, module: &ModuleNode)
    {
        self.collisions = collect_user_collisions(module);
        let (names, has_star) = collect_in_scope_names(module);
        self.in_scope_names = names; self.has_star_import = has_star; self.scope_tracked = true;
        self.needed_dataclasses = collect_module_shapes(module, &mut |fields| self.hoist_shape(fields));
    }

    /// Register an anonymous `DictShape` and return its deduplicated `_TythonDict_N` name.
    pub fn hoist_shape(&mut self, fields: &[DictShapeField]) -> String
    {
        let sig: Vec<ShapeField> = fields.iter().map(|f| (f.key.clone(), self.emit_type_node(&f.type_node), f.required)).collect();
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
                format!("{}[{}]", self.typing_sym("Literal"), py_repr_literal(value))
            }
            TypeNode::Ellipsis { .. } => "...".to_string(),
            TypeNode::EmptyTuple { .. } => "tuple[()]".to_string(),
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
                    return format!("{}[{}]", self.typing_sym("Literal"), vals.join(", "));
                }
                members.iter().map(|m| self.emit_type_node(m)).collect::<Vec<_>>().join(" | ")
            }
            TypeNode::Callable { params, ret, .. } =>
            {
                self.needed_abc.insert("Callable".into());
                let args_str = if params.len() == 1 && matches!(params[0], TypeNode::Ellipsis { .. }) { "...".to_string() }
                else if params.len() == 1 && matches!(&params[0], TypeNode::Named { name, .. } if name == "Concatenate" || self.active_type_params.contains(name) || matches!(self.type_env.get(name), Some(TType::TypeVar { name: tn, .. }) if tn.starts_with("__ps::"))) { self.emit_type_node(&params[0]) }
                else { let ps: Vec<String> = params.iter().map(|p| self.emit_type_node(p)).collect(); format!("[{}]", ps.join(", ")) };
                format!("{}[{args_str}, {}]", self.abc_sym("Callable"), self.emit_type_node(ret))
            }
            TypeNode::Annotated { inner, meta, .. } =>
            {
                self.needed_typing.insert("Annotated".into());
                let mut parts = vec![self.emit_type_node(inner)];
                parts.extend(meta.iter().map(crate::codegen::expr_emit::emit_expr));
                format!("{}[{}]", self.typing_sym("Annotated"), parts.join(", "))
            }
            TypeNode::Named { name, args, .. } => self.emit_named(name, args),
        }
    }

    fn emit_named(&mut self, name: &str, args: &[TypeNode]) -> String
    {
        if name == "unknown" { return "object".to_string(); }
        if matches!(name, "TypeIs" | "typing.TypeIs") { return "bool".to_string(); }
        if matches!(name, "never" | "Never" | "typing.Never" | "NoReturn" | "typing.NoReturn")
        {
            if name.starts_with("typing.") || !self.collisions.contains(name) { self.needed_typing.insert("Never".into()); return self.typing_sym("Never"); }
            return name.to_string();
        }
        if matches!(name, "Union" | "typing.Union") { return args.iter().map(|a| self.emit_type_node(a)).collect::<Vec<_>>().join(" | "); }
        if matches!(name, "Optional" | "typing.Optional") && !args.is_empty() { return format!("{} | None", self.emit_type_node(&args[0])); }
        let base = if let Some(t) = typing_direct(name)
        {
            if name.starts_with("typing.") || !self.collisions.contains(t) { self.needed_typing.insert(t.into()); self.typing_sym(t) } else { name.to_string() }
        }
        else if let Some(a) = abc_direct(name)
        {
            if name.contains('.') || !self.collisions.contains(a) { self.needed_abc.insert(a.into()); self.abc_sym(a) } else { name.to_string() }
        }
        else { builtin_alias(name).unwrap_or(name).to_string() };
        if args.is_empty() { return base; }
        let rendered: Vec<String> = args.iter().map(|a| self.emit_type_node(a)).collect();
        format!("{base}[{}]", rendered.join(", "))
    }

    /// Render an inferred `TType` for variable annotations, or `None` if opaque.
    pub fn emit_ttype(&mut self, t: &TType) -> Option<String> { emit_ttype_inner(self, t) }

    /// Compute the emitted type annotation string for a `VarDecl` statement.
    pub fn format_var_annotation(&mut self, id: NodeId, kind: VarKind, ann: Option<&TypeNode>) -> String
    {
        let t_str = if let Some(node) = ann { Some(self.emit_type_node(node)) }
        else if let Some(inferred) = self.var_types.get(&id).cloned() { self.emit_ttype(&inferred) }
        else { None };
        let already_wrapped = matches!(ann, Some(TypeNode::Named { name, .. }) if matches!(name.as_str(), "Final" | "typing.Final" | "ClassVar" | "typing.ClassVar"));
        if kind == VarKind::Const && !already_wrapped
        {
            self.needed_typing.insert("Final".into());
            let fin = self.typing_sym("Final");
            return match t_str { Some(s) => format!("{fin}[{s}]"), None => fin };
        }
        t_str.unwrap_or_else(|| "object".into())
    }
}
