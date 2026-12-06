//! Copying a part's or an imported module's naga module into the composed one: its own items
//! renamed apart, the names bound for it (the prelude's, a stub's) mapped onto the composed
//! module's items, every module-level handle remapped.
//!
//! Every naga item, type and expression carrying a handle is destructured in full, so a naga
//! update adding a field or a variant is a compile error here rather than a reference left
//! pointing into the source's module. Statements are matched by variant only: their handles are
//! their function's expressions, but for a call's function.

use naga::diagnostic_filter::DiagnosticFilterNode;
use naga::proc::NameKey;
use naga::{
    Arena, ArraySize, Block, Constant, CooperativeData, EntryPoint, Expression, Function,
    FunctionArgument, FunctionResult, GlobalVariable, Handle, ImageQuery, LocalVariable, Module,
    Override, PredeclaredType, SampleLevel, SpecialTypes, Statement, StructMember, Type, TypeInner,
};
use std::collections::HashMap;
use utils::{Error, Result, unsupported_error};

/// A named item of a composed module.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Item {
    Type(Handle<Type>),
    Constant(Handle<Constant>),
    Override(Handle<Override>),
    Global(Handle<GlobalVariable>),
    Function(Handle<Function>),
}

impl Item {
    pub(super) fn name_key(self) -> NameKey {
        match self {
            Item::Type(handle) => NameKey::Type(handle),
            Item::Constant(handle) => NameKey::Constant(handle),
            Item::Override(handle) => NameKey::Override(handle),
            Item::Global(handle) => NameKey::GlobalVariable(handle),
            Item::Function(handle) => NameKey::Function(handle),
        }
    }
}

/// The prelude's named items, by name, with their handles in the composed module: the prelude is
/// the composed module's start, and copying only appends to it. One map holds every kind, since
/// WGSL declares no two module-scope items of one name.
pub(super) struct PreludeItems(HashMap<String, Item>);

impl PreludeItems {
    pub(super) fn of(prelude: &Module) -> Self {
        let named = |name: &Option<String>, item: Item| Some((name.clone()?, item));
        let types =
            (prelude.types.iter()).filter_map(|(handle, ty)| named(&ty.name, Item::Type(handle)));
        let constants = (prelude.constants.iter())
            .filter_map(|(handle, constant)| named(&constant.name, Item::Constant(handle)));
        let overrides = (prelude.overrides.iter())
            .filter_map(|(handle, item)| named(&item.name, Item::Override(handle)));
        let globals = (prelude.global_variables.iter())
            .filter_map(|(handle, global)| named(&global.name, Item::Global(handle)));
        let functions = (prelude.functions.iter())
            .filter_map(|(handle, function)| named(&function.name, Item::Function(handle)));
        Self(
            types
                .chain(constants)
                .chain(overrides)
                .chain(globals)
                .chain(functions)
                .collect(),
        )
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&String, Item)> {
        self.0.iter().map(|(name, item)| (name, *item))
    }

    pub(super) fn item(&self, name: &str) -> Option<Item> {
        self.0.get(name).copied()
    }

    pub(super) fn items(&self) -> &HashMap<String, Item> {
        &self.0
    }
}

/// Whether a copied struct keeps its members' names, or prefixes them like the items.
#[derive(Clone, Copy)]
pub(super) enum MemberNames {
    Kept,
    /// For a shader linked beside others into one pass, whose uniform members all become pins of
    /// that pass, so two shaders' members of one name would collide.
    Prefixed,
}

/// Copies every item `source` declares beyond `bound` - the names it uses, which the prelude or a
/// stub declares for it - named `<prefix><name>`, its functions' arguments and locals too (naga's
/// writer names them before the globals, so one named like a binding would rename it). Every use
/// of a name of `bound` is copied as a use of the item bound to it. Returns the source's own named
/// items, by the name it wrote.
pub(super) fn copy_items(
    source: &Module,
    composed: &mut Module,
    bound: &HashMap<String, Item>,
    prefix: &str,
    member_names: MemberNames,
) -> Result<HashMap<String, Item>> {
    copy_named_items(&mut Copier::new(
        source,
        composed,
        bound,
        prefix,
        member_names,
    ))
}

/// [`copy_items`], and `source`'s entry points, under their own names: a whole shader copied
/// into a module declaring what it calls.
pub(super) fn copy_shader(
    source: &Module,
    composed: &mut Module,
    bound: &HashMap<String, Item>,
    prefix: &str,
) -> Result<()> {
    let mut copier = Copier::new(source, composed, bound, prefix, MemberNames::Kept);
    copy_named_items(&mut copier)?;
    for entry_point in &source.entry_points {
        let copied = copier.copy_entry_point(entry_point)?;
        copier.composed.entry_points.push(copied);
    }
    Ok(())
}

fn copy_named_items(copier: &mut Copier) -> Result<HashMap<String, Item>> {
    let (source, bound) = (copier.source, copier.bound);
    // A predeclared type (`modf`'s result) is found by its key when an expression's type is
    // resolved, never through a handle the copy would follow.
    for &predeclared in source.special_types.predeclared_types.values() {
        copier.copy_type(predeclared)?;
    }

    // Only named items are the source's to name; an unnamed one (an array type) is copied by
    // what refers to it.
    let mut own_items = HashMap::new();
    let own = |name: &Option<String>| {
        name.as_ref()
            .filter(|name| !bound.contains_key(*name))
            .cloned()
    };
    for (handle, ty) in source.types.iter() {
        if let Some(name) = own(&ty.name)
            && copier.predeclared_key(handle).is_none()
        {
            own_items.insert(name, Item::Type(copier.copy_type(handle)?));
        }
    }
    for (handle, constant) in source.constants.iter() {
        if let Some(name) = own(&constant.name) {
            own_items.insert(name, Item::Constant(copier.copy_constant(handle)?));
        }
    }
    for (handle, item) in source.overrides.iter() {
        if let Some(name) = own(&item.name) {
            own_items.insert(name, Item::Override(copier.copy_override(handle)?));
        }
    }
    for (handle, global) in source.global_variables.iter() {
        if let Some(name) = own(&global.name) {
            own_items.insert(name, Item::Global(copier.copy_global(handle)?));
        }
    }
    for (handle, function) in source.functions.iter() {
        if let Some(name) = own(&function.name) {
            own_items.insert(name, Item::Function(copier.copy_function(handle)?));
        }
    }
    Ok(own_items)
}

/// Copies a source's items into the composed module, each once, and returns its handle there.
struct Copier<'a> {
    source: &'a Module,
    composed: &'a mut Module,
    bound: &'a HashMap<String, Item>,
    prefix: &'a str,
    member_names: MemberNames,
    types: HashMap<Handle<Type>, Handle<Type>>,
    constants: HashMap<Handle<Constant>, Handle<Constant>>,
    overrides: HashMap<Handle<Override>, Handle<Override>>,
    globals: HashMap<Handle<GlobalVariable>, Handle<GlobalVariable>>,
    functions: HashMap<Handle<Function>, Handle<Function>>,
    global_expressions: HashMap<Handle<Expression>, Handle<Expression>>,
    diagnostic_filters: HashMap<Handle<DiagnosticFilterNode>, Handle<DiagnosticFilterNode>>,
}

/// Where an expression lives: a function's expressions refer to their own arena, which is
/// copied whole, so only the module's are remapped.
#[derive(Clone, Copy)]
enum Scope {
    Module,
    Function,
}

impl<'a> Copier<'a> {
    fn new(
        source: &'a Module,
        composed: &'a mut Module,
        bound: &'a HashMap<String, Item>,
        prefix: &'a str,
        member_names: MemberNames,
    ) -> Self {
        Self {
            source,
            composed,
            bound,
            prefix,
            member_names,
            types: HashMap::new(),
            constants: HashMap::new(),
            overrides: HashMap::new(),
            globals: HashMap::new(),
            functions: HashMap::new(),
            global_expressions: HashMap::new(),
            diagnostic_filters: HashMap::new(),
        }
    }

    fn copy_type(&mut self, handle: Handle<Type>) -> Result<Handle<Type>> {
        if let Some(&copied) = self.types.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        let Type { name, inner } = &source.types[handle];
        let copied = if let Some(Item::Type(bound)) = self.bound_item(name) {
            bound
        } else if let Some(key) = self.predeclared_key(handle) {
            // A predeclared type (`modf`'s result) keeps its name: the composed module has one per
            // key, shared by the parts.
            match self.composed.special_types.predeclared_types.get(key) {
                Some(&existing) => existing,
                None => {
                    let inner = self.copy_type_inner(inner)?;
                    let copied = self.composed.types.insert(
                        Type {
                            name: name.clone(),
                            inner,
                        },
                        source.types.get_span(handle),
                    );
                    self.composed
                        .special_types
                        .predeclared_types
                        .insert(key.clone(), copied);
                    copied
                }
            }
        } else {
            self.verify_no_ray_tracing_or_external_texture(handle)?;
            let inner = self.copy_type_inner(inner)?;
            self.composed.types.insert(
                Type {
                    name: self.renamed(name),
                    inner,
                },
                source.types.get_span(handle),
            )
        };
        self.types.insert(handle, copied);
        Ok(copied)
    }

    fn verify_no_ray_tracing_or_external_texture(&self, handle: Handle<Type>) -> Result<()> {
        let SpecialTypes {
            ray_desc,
            ray_intersection,
            ray_vertex_return,
            external_texture_params,
            external_texture_transfer_function,
            predeclared_types: _,
        } = &self.source.special_types;
        if [
            ray_desc,
            ray_intersection,
            ray_vertex_return,
            external_texture_params,
            external_texture_transfer_function,
        ]
        .contains(&&Some(handle))
        {
            return Err(unsupported_error!(
                "ray tracing or external textures in a composed shader part"
            ));
        }
        Ok(())
    }

    fn copy_type_inner(&mut self, inner: &TypeInner) -> Result<TypeInner> {
        Ok(match inner {
            TypeInner::Scalar(_)
            | TypeInner::Vector { .. }
            | TypeInner::Matrix { .. }
            | TypeInner::CooperativeMatrix { .. }
            | TypeInner::Atomic(_)
            | TypeInner::ValuePointer { .. }
            | TypeInner::Image { .. }
            | TypeInner::Sampler { .. }
            | TypeInner::AccelerationStructure { .. }
            | TypeInner::RayQuery { .. } => inner.clone(),
            TypeInner::Pointer { base, space } => TypeInner::Pointer {
                base: self.copy_type(*base)?,
                space: *space,
            },
            TypeInner::Array { base, size, stride } => TypeInner::Array {
                base: self.copy_type(*base)?,
                size: self.copy_array_size(*size)?,
                stride: *stride,
            },
            TypeInner::BindingArray { base, size } => TypeInner::BindingArray {
                base: self.copy_type(*base)?,
                size: self.copy_array_size(*size)?,
            },
            TypeInner::Struct { members, span } => TypeInner::Struct {
                members: members
                    .iter()
                    .map(|member| {
                        let StructMember {
                            name,
                            ty,
                            binding,
                            offset,
                        } = member;
                        Ok(StructMember {
                            name: match self.member_names {
                                MemberNames::Kept => name.clone(),
                                MemberNames::Prefixed => self.renamed(name),
                            },
                            ty: self.copy_type(*ty)?,
                            binding: binding.clone(),
                            offset: *offset,
                        })
                    })
                    .collect::<Result<_>>()?,
                span: *span,
            },
        })
    }

    fn copy_array_size(&mut self, size: ArraySize) -> Result<ArraySize> {
        Ok(match size {
            ArraySize::Constant(_) | ArraySize::Dynamic => size,
            ArraySize::Pending(item) => ArraySize::Pending(self.copy_override(item)?),
        })
    }

    fn copy_constant(&mut self, handle: Handle<Constant>) -> Result<Handle<Constant>> {
        if let Some(&copied) = self.constants.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        let Constant { name, ty, init } = &source.constants[handle];
        let copied = match self.bound_item(name) {
            Some(Item::Constant(bound)) => bound,
            Some(_) | None => {
                let constant = Constant {
                    name: self.renamed(name),
                    ty: self.copy_type(*ty)?,
                    init: self.copy_global_expression(*init)?,
                };
                self.composed
                    .constants
                    .append(constant, source.constants.get_span(handle))
            }
        };
        self.constants.insert(handle, copied);
        Ok(copied)
    }

    fn copy_override(&mut self, handle: Handle<Override>) -> Result<Handle<Override>> {
        if let Some(&copied) = self.overrides.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        let Override { name, id, ty, init } = &source.overrides[handle];
        let copied = match self.bound_item(name) {
            Some(Item::Override(bound)) => bound,
            Some(_) | None => {
                let item = Override {
                    name: self.renamed(name),
                    id: *id,
                    ty: self.copy_type(*ty)?,
                    init: init
                        .map(|init| self.copy_global_expression(init))
                        .transpose()?,
                };
                self.composed
                    .overrides
                    .append(item, source.overrides.get_span(handle))
            }
        };
        self.overrides.insert(handle, copied);
        Ok(copied)
    }

    fn copy_global(&mut self, handle: Handle<GlobalVariable>) -> Result<Handle<GlobalVariable>> {
        if let Some(&copied) = self.globals.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        let GlobalVariable {
            name,
            space,
            binding,
            ty,
            init,
            memory_decorations,
        } = &source.global_variables[handle];
        let copied = match self.bound_item(name) {
            Some(Item::Global(bound)) => bound,
            Some(_) | None => {
                let global = GlobalVariable {
                    name: self.renamed(name),
                    space: *space,
                    binding: *binding,
                    ty: self.copy_type(*ty)?,
                    init: init
                        .map(|init| self.copy_global_expression(init))
                        .transpose()?,
                    memory_decorations: *memory_decorations,
                };
                self.composed
                    .global_variables
                    .append(global, source.global_variables.get_span(handle))
            }
        };
        self.globals.insert(handle, copied);
        Ok(copied)
    }

    fn copy_global_expression(&mut self, handle: Handle<Expression>) -> Result<Handle<Expression>> {
        if let Some(&copied) = self.global_expressions.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        let expression =
            self.remap_expression(&source.global_expressions[handle], Scope::Module)?;
        let copied = self
            .composed
            .global_expressions
            .append(expression, source.global_expressions.get_span(handle));
        self.global_expressions.insert(handle, copied);
        Ok(copied)
    }

    fn copy_function(&mut self, handle: Handle<Function>) -> Result<Handle<Function>> {
        if let Some(&copied) = self.functions.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        // A stub's calls are calls of the function bound to its name.
        if let Some(Item::Function(bound)) = self.bound_item(&source.functions[handle].name) {
            self.functions.insert(handle, bound);
            return Ok(bound);
        }
        let function = self.remapped_function(&source.functions[handle])?;
        let copied = self
            .composed
            .functions
            .append(function, source.functions.get_span(handle));
        self.functions.insert(handle, copied);
        Ok(copied)
    }

    /// `function`'s copy, every handle it holds remapped.
    fn remapped_function(&mut self, function: &Function) -> Result<Function> {
        let Function {
            name,
            arguments,
            result,
            local_variables,
            expressions,
            named_expressions,
            body,
            diagnostic_filter_leaf,
        } = function;
        let arguments = arguments
            .iter()
            .map(|FunctionArgument { name, ty, binding }| {
                Ok(FunctionArgument {
                    name: self.renamed(name),
                    ty: self.copy_type(*ty)?,
                    binding: binding.clone(),
                })
            })
            .collect::<Result<_>>()?;
        let result = result
            .as_ref()
            .map(|FunctionResult { ty, binding }| {
                Ok::<_, Error>(FunctionResult {
                    ty: self.copy_type(*ty)?,
                    binding: binding.clone(),
                })
            })
            .transpose()?;
        let mut copied_locals = Arena::new();
        for (local, LocalVariable { name, ty, init }) in local_variables.iter() {
            let local_variable = LocalVariable {
                name: self.renamed(name),
                ty: self.copy_type(*ty)?,
                init: *init,
            };
            copied_locals.append(local_variable, local_variables.get_span(local));
        }
        let mut copied_expressions = Arena::new();
        for (expression_handle, expression) in expressions.iter() {
            let expression = self.remap_expression(expression, Scope::Function)?;
            copied_expressions.append(expression, expressions.get_span(expression_handle));
        }
        let mut body = body.clone();
        self.remap_block(&mut body)?;

        Ok(Function {
            name: self.renamed(name),
            arguments,
            result,
            local_variables: copied_locals,
            expressions: copied_expressions,
            named_expressions: named_expressions
                .iter()
                .map(|(expression, name)| (*expression, self.prefixed(name)))
                .collect(),
            body,
            diagnostic_filter_leaf: diagnostic_filter_leaf
                .map(|filter| self.copy_diagnostic_filter(filter))
                .transpose()?,
        })
    }

    fn copy_entry_point(&mut self, entry_point: &EntryPoint) -> Result<EntryPoint> {
        let EntryPoint {
            name,
            stage,
            early_depth_test,
            workgroup_size,
            workgroup_size_overrides,
            function,
            mesh_info,
            task_payload,
            incoming_ray_payload,
        } = entry_point;
        if workgroup_size_overrides.is_some()
            || mesh_info.is_some()
            || task_payload.is_some()
            || incoming_ray_payload.is_some()
        {
            return Err(unsupported_error!(
                "copying the entry point `{name}`, of a workgroup size set by overrides, or a mesh, task or ray tracing one"
            ));
        }
        Ok(EntryPoint {
            name: name.clone(),
            stage: *stage,
            early_depth_test: *early_depth_test,
            workgroup_size: *workgroup_size,
            workgroup_size_overrides: None,
            function: self.remapped_function(function)?,
            mesh_info: None,
            task_payload: None,
            incoming_ray_payload: None,
        })
    }

    fn copy_diagnostic_filter(
        &mut self,
        handle: Handle<DiagnosticFilterNode>,
    ) -> Result<Handle<DiagnosticFilterNode>> {
        if let Some(&copied) = self.diagnostic_filters.get(&handle) {
            return Ok(copied);
        }
        let source = self.source;
        let DiagnosticFilterNode { inner, parent } = &source.diagnostic_filters[handle];
        let node = DiagnosticFilterNode {
            inner: inner.clone(),
            parent: parent
                .map(|parent| self.copy_diagnostic_filter(parent))
                .transpose()?,
        };
        let copied = self
            .composed
            .diagnostic_filters
            .append(node, source.diagnostic_filters.get_span(handle));
        self.diagnostic_filters.insert(handle, copied);
        Ok(copied)
    }

    /// Only a call names a module-level item; every other handle in a statement is one of its
    /// function's expressions.
    fn remap_block(&mut self, block: &mut Block) -> Result<()> {
        for statement in block.iter_mut() {
            match statement {
                Statement::Call {
                    function,
                    arguments: _,
                    result: _,
                } => *function = self.copy_function(*function)?,
                Statement::Block(inner) => self.remap_block(inner)?,
                Statement::If {
                    condition: _,
                    accept,
                    reject,
                } => {
                    self.remap_block(accept)?;
                    self.remap_block(reject)?;
                }
                Statement::Switch { selector: _, cases } => {
                    for case in cases {
                        self.remap_block(&mut case.body)?;
                    }
                }
                Statement::Loop {
                    body,
                    continuing,
                    break_if: _,
                } => {
                    self.remap_block(body)?;
                    self.remap_block(continuing)?;
                }
                Statement::Emit(_)
                | Statement::Break
                | Statement::Continue
                | Statement::Return { .. }
                | Statement::Kill
                | Statement::ControlBarrier(_)
                | Statement::MemoryBarrier(_)
                | Statement::Store { .. }
                | Statement::ImageStore { .. }
                | Statement::Atomic { .. }
                | Statement::ImageAtomic { .. }
                | Statement::WorkGroupUniformLoad { .. }
                | Statement::RayQuery { .. }
                | Statement::RayPipelineFunction(_)
                | Statement::SubgroupBallot { .. }
                | Statement::SubgroupGather { .. }
                | Statement::SubgroupCollectiveOperation { .. }
                | Statement::CooperativeStore { .. } => {}
            }
        }
        Ok(())
    }

    fn remap_expression(&mut self, expression: &Expression, scope: Scope) -> Result<Expression> {
        let mut expression = expression.clone();
        match &mut expression {
            Expression::Literal(_)
            | Expression::FunctionArgument(_)
            | Expression::LocalVariable(_)
            | Expression::RayQueryProceedResult
            | Expression::SubgroupBallotResult => {}
            Expression::Constant(constant) => *constant = self.copy_constant(*constant)?,
            Expression::Override(item) => *item = self.copy_override(*item)?,
            Expression::ZeroValue(ty)
            | Expression::AtomicResult { ty, comparison: _ }
            | Expression::WorkGroupUniformLoadResult { ty }
            | Expression::SubgroupOperationResult { ty } => *ty = self.copy_type(*ty)?,
            Expression::GlobalVariable(global) => *global = self.copy_global(*global)?,
            Expression::CallResult(function) => *function = self.copy_function(*function)?,
            Expression::Compose { ty, components } => {
                *ty = self.copy_type(*ty)?;
                for component in components {
                    self.remap_operand(component, scope)?;
                }
            }
            Expression::Access { base, index } => {
                self.remap_operand(base, scope)?;
                self.remap_operand(index, scope)?;
            }
            Expression::AccessIndex { base, index: _ } => self.remap_operand(base, scope)?,
            Expression::Splat { size: _, value } => self.remap_operand(value, scope)?,
            Expression::Swizzle {
                size: _,
                vector,
                pattern: _,
            } => self.remap_operand(vector, scope)?,
            Expression::Load { pointer } => self.remap_operand(pointer, scope)?,
            Expression::ImageSample {
                image,
                sampler,
                gather: _,
                coordinate,
                array_index,
                offset,
                level,
                depth_ref,
                clamp_to_edge: _,
            } => {
                self.remap_operand(image, scope)?;
                self.remap_operand(sampler, scope)?;
                self.remap_operand(coordinate, scope)?;
                self.remap_optional_operand(array_index, scope)?;
                self.remap_optional_operand(offset, scope)?;
                self.remap_optional_operand(depth_ref, scope)?;
                match level {
                    SampleLevel::Auto | SampleLevel::Zero => {}
                    SampleLevel::Exact(level) | SampleLevel::Bias(level) => {
                        self.remap_operand(level, scope)?;
                    }
                    SampleLevel::Gradient { x, y } => {
                        self.remap_operand(x, scope)?;
                        self.remap_operand(y, scope)?;
                    }
                }
            }
            Expression::ImageLoad {
                image,
                coordinate,
                array_index,
                sample,
                level,
            } => {
                self.remap_operand(image, scope)?;
                self.remap_operand(coordinate, scope)?;
                self.remap_optional_operand(array_index, scope)?;
                self.remap_optional_operand(sample, scope)?;
                self.remap_optional_operand(level, scope)?;
            }
            Expression::ImageQuery { image, query } => {
                self.remap_operand(image, scope)?;
                match query {
                    ImageQuery::Size { level } => self.remap_optional_operand(level, scope)?,
                    ImageQuery::NumLevels | ImageQuery::NumLayers | ImageQuery::NumSamples => {}
                }
            }
            Expression::Unary { op: _, expr }
            | Expression::Derivative {
                axis: _,
                ctrl: _,
                expr,
            }
            | Expression::As {
                expr,
                kind: _,
                convert: _,
            }
            | Expression::ArrayLength(expr) => self.remap_operand(expr, scope)?,
            Expression::Relational { fun: _, argument } => self.remap_operand(argument, scope)?,
            Expression::Binary { op: _, left, right } => {
                self.remap_operand(left, scope)?;
                self.remap_operand(right, scope)?;
            }
            Expression::Select {
                condition,
                accept,
                reject,
            } => {
                self.remap_operand(condition, scope)?;
                self.remap_operand(accept, scope)?;
                self.remap_operand(reject, scope)?;
            }
            Expression::Math {
                fun: _,
                arg,
                arg1,
                arg2,
                arg3,
            } => {
                self.remap_operand(arg, scope)?;
                self.remap_optional_operand(arg1, scope)?;
                self.remap_optional_operand(arg2, scope)?;
                self.remap_optional_operand(arg3, scope)?;
            }
            Expression::RayQueryVertexPositions {
                query,
                committed: _,
            }
            | Expression::RayQueryGetIntersection {
                query,
                committed: _,
            } => self.remap_operand(query, scope)?,
            Expression::CooperativeLoad {
                columns: _,
                rows: _,
                role: _,
                data,
            } => {
                let CooperativeData {
                    pointer,
                    stride,
                    row_major: _,
                } = data;
                self.remap_operand(pointer, scope)?;
                self.remap_operand(stride, scope)?;
            }
            Expression::CooperativeMultiplyAdd { a, b, c } => {
                self.remap_operand(a, scope)?;
                self.remap_operand(b, scope)?;
                self.remap_operand(c, scope)?;
            }
        }
        Ok(expression)
    }

    fn remap_operand(&mut self, operand: &mut Handle<Expression>, scope: Scope) -> Result<()> {
        match scope {
            Scope::Module => *operand = self.copy_global_expression(*operand)?,
            Scope::Function => {}
        }
        Ok(())
    }

    fn remap_optional_operand(
        &mut self,
        operand: &mut Option<Handle<Expression>>,
        scope: Scope,
    ) -> Result<()> {
        match operand {
            Some(operand) => self.remap_operand(operand, scope),
            None => Ok(()),
        }
    }

    fn renamed(&self, name: &Option<String>) -> Option<String> {
        name.as_deref().map(|name| self.prefixed(name))
    }

    fn prefixed(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    fn bound_item(&self, name: &Option<String>) -> Option<Item> {
        self.bound.get(name.as_deref()?).copied()
    }

    fn predeclared_key(&self, handle: Handle<Type>) -> Option<&'a PredeclaredType> {
        let source = self.source;
        (source.special_types.predeclared_types.iter())
            .find_map(|(key, predeclared)| (*predeclared == handle).then_some(key))
    }
}
