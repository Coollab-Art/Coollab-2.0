//! Importing a part's module into the composed one: its own items renamed apart, the prelude's
//! mapped by name onto the composed module's single copy, every module-level handle remapped.
//!
//! Every naga item and expression carrying a handle is destructured in full, so a naga update
//! adding a field or a variant is a compile error here rather than a reference left pointing into
//! the part's module.

use naga::diagnostic_filter::DiagnosticFilterNode;
use naga::{
    Arena, Block, Constant, Expression, Function, FunctionArgument, FunctionResult, GlobalVariable,
    Handle, LocalVariable, Module, Override, Statement, StructMember, Type, TypeInner,
};
use std::collections::{HashMap, HashSet};
use utils::{Result, unsupported_error, user_error};

/// The prelude's named items, by name, with their handles in the composed module: the prelude is
/// the composed module's start, and importing only appends to it.
pub(super) struct PreludeItems {
    types: HashMap<String, Handle<Type>>,
    constants: HashMap<String, Handle<Constant>>,
    overrides: HashMap<String, Handle<Override>>,
    globals: HashMap<String, Handle<GlobalVariable>>,
    functions: HashMap<String, Handle<Function>>,
}

impl PreludeItems {
    pub(super) fn of(prelude: &Module) -> Self {
        Self {
            types: by_name(prelude.types.iter().map(|(handle, ty)| (handle, &ty.name))),
            constants: by_name(
                prelude
                    .constants
                    .iter()
                    .map(|(handle, item)| (handle, &item.name)),
            ),
            overrides: by_name(
                prelude
                    .overrides
                    .iter()
                    .map(|(handle, item)| (handle, &item.name)),
            ),
            globals: by_name(
                prelude
                    .global_variables
                    .iter()
                    .map(|(handle, item)| (handle, &item.name)),
            ),
            functions: by_name(
                prelude
                    .functions
                    .iter()
                    .map(|(handle, item)| (handle, &item.name)),
            ),
        }
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &String> {
        self.types
            .keys()
            .chain(self.constants.keys())
            .chain(self.overrides.keys())
            .chain(self.globals.keys())
            .chain(self.functions.keys())
    }
}

fn by_name<'a, T: 'a>(
    items: impl Iterator<Item = (Handle<T>, &'a Option<String>)>,
) -> HashMap<String, Handle<T>> {
    items
        .filter_map(|(handle, name)| Some((name.clone()?, handle)))
        .collect()
}

/// Imports every item `part` declares beyond the prelude, named `<prefix><name>`, and returns
/// their names as the part wrote them.
pub(super) fn import_part(
    part: &Module,
    composed: &mut Module,
    prelude: &PreludeItems,
    prefix: &str,
) -> Result<HashSet<String>> {
    if part.diagnostic_filter_leaf.is_some() && composed.diagnostic_filter_leaf.is_none() {
        return Err(unsupported_error!(
            "a module-wide `diagnostic` directive in a part"
        ));
    }
    let mut importer = Importer {
        part,
        composed,
        prelude,
        prefix,
        types: HashMap::new(),
        constants: HashMap::new(),
        overrides: HashMap::new(),
        globals: HashMap::new(),
        functions: HashMap::new(),
        global_expressions: HashMap::new(),
        filters: HashMap::new(),
    };
    let mut own_names = HashSet::new();
    let mut own = |name: &Option<String>, in_prelude: bool| match name {
        Some(name) if !in_prelude => own_names.insert(name.clone()),
        _ => false,
    };

    // A predeclared type (`modf`'s result) is found by its key when an expression's type is
    // resolved, never through a handle the import would follow.
    for &predeclared in part.special_types.predeclared_types.values() {
        importer.ty(predeclared)?;
    }
    for (handle, ty) in part.types.iter() {
        if !importer.is_predeclared(handle) && own(&ty.name, is_in(&prelude.types, &ty.name)) {
            importer.ty(handle)?;
        }
    }
    for (handle, constant) in part.constants.iter() {
        if own(&constant.name, is_in(&prelude.constants, &constant.name)) {
            importer.constant(handle)?;
        }
    }
    for (handle, item) in part.overrides.iter() {
        if own(&item.name, is_in(&prelude.overrides, &item.name)) {
            importer.override_(handle)?;
        }
    }
    for (handle, global) in part.global_variables.iter() {
        if own(&global.name, is_in(&prelude.globals, &global.name)) {
            if global.binding.is_some() {
                return Err(user_error!(
                    "the part declares the binding `{}`",
                    global.name.as_deref().unwrap_or_default()
                )
                .fix("declare no `@group` or `@binding`: the shader's bindings are generated"));
            }
            importer.global(handle)?;
        }
    }
    for (handle, function) in part.functions.iter() {
        if own(&function.name, is_in(&prelude.functions, &function.name)) {
            importer.function(handle)?;
        }
    }
    Ok(own_names)
}

fn is_in<T>(items: &HashMap<String, Handle<T>>, name: &Option<String>) -> bool {
    name.as_ref().is_some_and(|name| items.contains_key(name))
}

struct Importer<'a> {
    part: &'a Module,
    composed: &'a mut Module,
    prelude: &'a PreludeItems,
    prefix: &'a str,
    types: HashMap<Handle<Type>, Handle<Type>>,
    constants: HashMap<Handle<Constant>, Handle<Constant>>,
    overrides: HashMap<Handle<Override>, Handle<Override>>,
    globals: HashMap<Handle<GlobalVariable>, Handle<GlobalVariable>>,
    functions: HashMap<Handle<Function>, Handle<Function>>,
    global_expressions: HashMap<Handle<Expression>, Handle<Expression>>,
    filters: HashMap<Handle<DiagnosticFilterNode>, Handle<DiagnosticFilterNode>>,
}

/// Where an expression lives: a function's expressions refer to their own arena, which is
/// copied whole, so only the module's are remapped.
#[derive(Clone, Copy)]
enum Scope {
    Module,
    Function,
}

impl Importer<'_> {
    fn renamed(&self, name: &Option<String>) -> Option<String> {
        name.as_ref().map(|name| format!("{}{name}", self.prefix))
    }

    fn prelude_handle<T>(
        items: &HashMap<String, Handle<T>>,
        name: &Option<String>,
    ) -> Option<Handle<T>> {
        items.get(name.as_ref()?).copied()
    }

    fn is_predeclared(&self, handle: Handle<Type>) -> bool {
        self.part
            .special_types
            .predeclared_types
            .values()
            .any(|predeclared| *predeclared == handle)
    }

    fn ty(&mut self, handle: Handle<Type>) -> Result<Handle<Type>> {
        if let Some(&imported) = self.types.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Type { name, inner } = &part.types[handle];
        let imported = if let Some(prelude) = Self::prelude_handle(&self.prelude.types, name) {
            prelude
        } else if let Some((key, _)) = part
            .special_types
            .predeclared_types
            .iter()
            .find(|(_, predeclared)| **predeclared == handle)
        {
            // A predeclared type (`modf`'s result) keeps its name: the composed module has one per
            // key, shared by the parts.
            match self.composed.special_types.predeclared_types.get(key) {
                Some(&existing) => existing,
                None => {
                    let inner = self.type_inner(inner)?;
                    let imported = self.composed.types.insert(
                        Type {
                            name: name.clone(),
                            inner,
                        },
                        part.types.get_span(handle),
                    );
                    self.composed
                        .special_types
                        .predeclared_types
                        .insert(key.clone(), imported);
                    imported
                }
            }
        } else {
            self.verify_not_special(handle)?;
            let inner = self.type_inner(inner)?;
            self.composed.types.insert(
                Type {
                    name: self.renamed(name),
                    inner,
                },
                part.types.get_span(handle),
            )
        };
        self.types.insert(handle, imported);
        Ok(imported)
    }

    fn verify_not_special(&self, handle: Handle<Type>) -> Result<()> {
        let naga::SpecialTypes {
            ray_desc,
            ray_intersection,
            ray_vertex_return,
            external_texture_params,
            external_texture_transfer_function,
            predeclared_types: _,
        } = &self.part.special_types;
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

    fn type_inner(&mut self, inner: &TypeInner) -> Result<TypeInner> {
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
                base: self.ty(*base)?,
                space: *space,
            },
            TypeInner::Array { base, size, stride } => TypeInner::Array {
                base: self.ty(*base)?,
                size: self.array_size(*size)?,
                stride: *stride,
            },
            TypeInner::BindingArray { base, size } => TypeInner::BindingArray {
                base: self.ty(*base)?,
                size: self.array_size(*size)?,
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
                            name: name.clone(),
                            ty: self.ty(*ty)?,
                            binding: binding.clone(),
                            offset: *offset,
                        })
                    })
                    .collect::<Result<_>>()?,
                span: *span,
            },
        })
    }

    fn array_size(&mut self, size: naga::ArraySize) -> Result<naga::ArraySize> {
        Ok(match size {
            naga::ArraySize::Constant(_) | naga::ArraySize::Dynamic => size,
            naga::ArraySize::Pending(item) => naga::ArraySize::Pending(self.override_(item)?),
        })
    }

    fn constant(&mut self, handle: Handle<Constant>) -> Result<Handle<Constant>> {
        if let Some(&imported) = self.constants.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Constant { name, ty, init } = &part.constants[handle];
        let imported = match Self::prelude_handle(&self.prelude.constants, name) {
            Some(prelude) => prelude,
            None => {
                let constant = Constant {
                    name: self.renamed(name),
                    ty: self.ty(*ty)?,
                    init: self.global_expression(*init)?,
                };
                (self.composed.constants).append(constant, part.constants.get_span(handle))
            }
        };
        self.constants.insert(handle, imported);
        Ok(imported)
    }

    fn override_(&mut self, handle: Handle<Override>) -> Result<Handle<Override>> {
        if let Some(&imported) = self.overrides.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Override { name, id, ty, init } = &part.overrides[handle];
        let imported = match Self::prelude_handle(&self.prelude.overrides, name) {
            Some(prelude) => prelude,
            None => {
                let item = Override {
                    name: self.renamed(name),
                    id: *id,
                    ty: self.ty(*ty)?,
                    init: init.map(|init| self.global_expression(init)).transpose()?,
                };
                (self.composed.overrides).append(item, part.overrides.get_span(handle))
            }
        };
        self.overrides.insert(handle, imported);
        Ok(imported)
    }

    fn global(&mut self, handle: Handle<GlobalVariable>) -> Result<Handle<GlobalVariable>> {
        if let Some(&imported) = self.globals.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let GlobalVariable {
            name,
            space,
            binding,
            ty,
            init,
            memory_decorations,
        } = &part.global_variables[handle];
        let imported = match Self::prelude_handle(&self.prelude.globals, name) {
            Some(prelude) => prelude,
            None => {
                let global = GlobalVariable {
                    name: self.renamed(name),
                    space: *space,
                    binding: binding.clone(),
                    ty: self.ty(*ty)?,
                    init: init.map(|init| self.global_expression(init)).transpose()?,
                    memory_decorations: *memory_decorations,
                };
                (self.composed.global_variables)
                    .append(global, part.global_variables.get_span(handle))
            }
        };
        self.globals.insert(handle, imported);
        Ok(imported)
    }

    fn global_expression(&mut self, handle: Handle<Expression>) -> Result<Handle<Expression>> {
        if let Some(&imported) = self.global_expressions.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let expression = self.expression(&part.global_expressions[handle], Scope::Module)?;
        let imported = (self.composed.global_expressions)
            .append(expression, part.global_expressions.get_span(handle));
        self.global_expressions.insert(handle, imported);
        Ok(imported)
    }

    fn function(&mut self, handle: Handle<Function>) -> Result<Handle<Function>> {
        if let Some(&imported) = self.functions.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Function {
            name,
            arguments,
            result,
            local_variables,
            expressions,
            named_expressions,
            body,
            diagnostic_filter_leaf,
        } = &part.functions[handle];
        if let Some(prelude) = Self::prelude_handle(&self.prelude.functions, name) {
            self.functions.insert(handle, prelude);
            return Ok(prelude);
        }

        let arguments = arguments
            .iter()
            .map(|FunctionArgument { name, ty, binding }| {
                Ok(FunctionArgument {
                    name: name.clone(),
                    ty: self.ty(*ty)?,
                    binding: binding.clone(),
                })
            })
            .collect::<Result<_>>()?;
        let result = match result {
            Some(FunctionResult { ty, binding }) => Some(FunctionResult {
                ty: self.ty(*ty)?,
                binding: binding.clone(),
            }),
            None => None,
        };
        let mut imported_locals = Arena::new();
        for (local, LocalVariable { name, ty, init }) in local_variables.iter() {
            let local_variable = LocalVariable {
                name: name.clone(),
                ty: self.ty(*ty)?,
                init: *init,
            };
            imported_locals.append(local_variable, local_variables.get_span(local));
        }
        let mut imported_expressions = Arena::new();
        for (expression_handle, expression) in expressions.iter() {
            let expression = self.expression(expression, Scope::Function)?;
            imported_expressions.append(expression, expressions.get_span(expression_handle));
        }
        let mut body = body.clone();
        self.block(&mut body)?;

        let function = Function {
            name: self.renamed(name),
            arguments,
            result,
            local_variables: imported_locals,
            expressions: imported_expressions,
            named_expressions: named_expressions.clone(),
            body,
            diagnostic_filter_leaf: diagnostic_filter_leaf
                .map(|filter| self.filter(filter))
                .transpose()?,
        };
        let imported = (self.composed.functions).append(function, part.functions.get_span(handle));
        self.functions.insert(handle, imported);
        Ok(imported)
    }

    fn filter(
        &mut self,
        handle: Handle<DiagnosticFilterNode>,
    ) -> Result<Handle<DiagnosticFilterNode>> {
        if let Some(&imported) = self.filters.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let DiagnosticFilterNode { inner, parent } = &part.diagnostic_filters[handle];
        let node = DiagnosticFilterNode {
            inner: inner.clone(),
            parent: parent.map(|parent| self.filter(parent)).transpose()?,
        };
        let imported = (self.composed.diagnostic_filters)
            .append(node, part.diagnostic_filters.get_span(handle));
        self.filters.insert(handle, imported);
        Ok(imported)
    }

    /// Only a call names a module-level item; every other handle in a statement is one of its
    /// function's expressions.
    fn block(&mut self, block: &mut Block) -> Result<()> {
        for statement in block.iter_mut() {
            match statement {
                Statement::Call {
                    function,
                    arguments: _,
                    result: _,
                } => *function = self.function(*function)?,
                Statement::Block(inner) => self.block(inner)?,
                Statement::If {
                    condition: _,
                    accept,
                    reject,
                } => {
                    self.block(accept)?;
                    self.block(reject)?;
                }
                Statement::Switch { selector: _, cases } => {
                    for case in cases {
                        self.block(&mut case.body)?;
                    }
                }
                Statement::Loop {
                    body,
                    continuing,
                    break_if: _,
                } => {
                    self.block(body)?;
                    self.block(continuing)?;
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

    fn expression(&mut self, expression: &Expression, scope: Scope) -> Result<Expression> {
        let mut expression = expression.clone();
        match &mut expression {
            Expression::Literal(_)
            | Expression::FunctionArgument(_)
            | Expression::LocalVariable(_)
            | Expression::RayQueryProceedResult
            | Expression::SubgroupBallotResult => {}
            Expression::Constant(constant) => *constant = self.constant(*constant)?,
            Expression::Override(item) => *item = self.override_(*item)?,
            Expression::ZeroValue(ty)
            | Expression::AtomicResult { ty, comparison: _ }
            | Expression::WorkGroupUniformLoadResult { ty }
            | Expression::SubgroupOperationResult { ty } => *ty = self.ty(*ty)?,
            Expression::GlobalVariable(global) => *global = self.global(*global)?,
            Expression::CallResult(function) => *function = self.function(*function)?,
            Expression::Compose { ty, components } => {
                *ty = self.ty(*ty)?;
                for component in components {
                    self.operand(component, scope)?;
                }
            }
            Expression::Access { base, index } => {
                self.operand(base, scope)?;
                self.operand(index, scope)?;
            }
            Expression::AccessIndex { base, index: _ } => self.operand(base, scope)?,
            Expression::Splat { size: _, value } => self.operand(value, scope)?,
            Expression::Swizzle {
                size: _,
                vector,
                pattern: _,
            } => self.operand(vector, scope)?,
            Expression::Load { pointer } => self.operand(pointer, scope)?,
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
                self.operand(image, scope)?;
                self.operand(sampler, scope)?;
                self.operand(coordinate, scope)?;
                self.optional_operand(array_index, scope)?;
                self.optional_operand(offset, scope)?;
                self.optional_operand(depth_ref, scope)?;
                match level {
                    naga::SampleLevel::Auto | naga::SampleLevel::Zero => {}
                    naga::SampleLevel::Exact(level) | naga::SampleLevel::Bias(level) => {
                        self.operand(level, scope)?;
                    }
                    naga::SampleLevel::Gradient { x, y } => {
                        self.operand(x, scope)?;
                        self.operand(y, scope)?;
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
                self.operand(image, scope)?;
                self.operand(coordinate, scope)?;
                self.optional_operand(array_index, scope)?;
                self.optional_operand(sample, scope)?;
                self.optional_operand(level, scope)?;
            }
            Expression::ImageQuery { image, query } => {
                self.operand(image, scope)?;
                match query {
                    naga::ImageQuery::Size { level } => self.optional_operand(level, scope)?,
                    naga::ImageQuery::NumLevels
                    | naga::ImageQuery::NumLayers
                    | naga::ImageQuery::NumSamples => {}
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
            | Expression::ArrayLength(expr) => self.operand(expr, scope)?,
            Expression::Relational { fun: _, argument } => self.operand(argument, scope)?,
            Expression::Binary { op: _, left, right } => {
                self.operand(left, scope)?;
                self.operand(right, scope)?;
            }
            Expression::Select {
                condition,
                accept,
                reject,
            } => {
                self.operand(condition, scope)?;
                self.operand(accept, scope)?;
                self.operand(reject, scope)?;
            }
            Expression::Math {
                fun: _,
                arg,
                arg1,
                arg2,
                arg3,
            } => {
                self.operand(arg, scope)?;
                self.optional_operand(arg1, scope)?;
                self.optional_operand(arg2, scope)?;
                self.optional_operand(arg3, scope)?;
            }
            Expression::RayQueryVertexPositions {
                query,
                committed: _,
            }
            | Expression::RayQueryGetIntersection {
                query,
                committed: _,
            } => self.operand(query, scope)?,
            Expression::CooperativeLoad {
                columns: _,
                rows: _,
                role: _,
                data,
            } => {
                let naga::CooperativeData {
                    pointer,
                    stride,
                    row_major: _,
                } = data;
                self.operand(pointer, scope)?;
                self.operand(stride, scope)?;
            }
            Expression::CooperativeMultiplyAdd { a, b, c } => {
                self.operand(a, scope)?;
                self.operand(b, scope)?;
                self.operand(c, scope)?;
            }
        }
        Ok(expression)
    }

    fn operand(&mut self, operand: &mut Handle<Expression>, scope: Scope) -> Result<()> {
        match scope {
            Scope::Module => *operand = self.global_expression(*operand)?,
            Scope::Function => {}
        }
        Ok(())
    }

    fn optional_operand(
        &mut self,
        operand: &mut Option<Handle<Expression>>,
        scope: Scope,
    ) -> Result<()> {
        match operand {
            Some(operand) => self.operand(operand, scope),
            None => Ok(()),
        }
    }
}
