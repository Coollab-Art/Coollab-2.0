//! Importing a part's module into the composed one: its own items renamed apart, the prelude's
//! mapped by name onto the composed module's single copy, every module-level handle remapped.
//!
//! Every naga item, type and expression carrying a handle is destructured in full, so a naga
//! update adding a field or a variant is a compile error here rather than a reference left
//! pointing into the part's module. Statements are matched by variant only: their handles are
//! their function's expressions, but for a call's function.

use naga::diagnostic_filter::DiagnosticFilterNode;
use naga::proc::NameKey;
use naga::{
    Arena, ArraySize, Block, Constant, CooperativeData, Expression, Function, FunctionArgument,
    FunctionResult, GlobalVariable, Handle, ImageQuery, LocalVariable, Module, Override,
    SampleLevel, SpecialTypes, Statement, StructMember, Type, TypeInner,
};
use std::collections::HashMap;
use utils::{Result, unsupported_error};

/// A named item of a composed module.
#[derive(Clone, Copy, Debug)]
pub enum Item {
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
            types: by_name(
                prelude
                    .types
                    .iter()
                    .map(|(handle, item)| (handle, &item.name)),
            ),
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
                (prelude.global_variables.iter()).map(|(handle, item)| (handle, &item.name)),
            ),
            functions: by_name(
                prelude
                    .functions
                    .iter()
                    .map(|(handle, item)| (handle, &item.name)),
            ),
        }
    }

    pub(super) fn item(&self, name: &str) -> Option<Item> {
        (self.types.get(name).copied().map(Item::Type))
            .or_else(|| self.constants.get(name).copied().map(Item::Constant))
            .or_else(|| self.overrides.get(name).copied().map(Item::Override))
            .or_else(|| self.globals.get(name).copied().map(Item::Global))
            .or_else(|| self.functions.get(name).copied().map(Item::Function))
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

/// Imports every item `part` declares beyond the prelude, named `<prefix><name>`, its functions'
/// arguments and locals too (naga's writer names them before the globals, so one named like a
/// binding would rename it). Returns the part's own named items, by the name the part wrote.
pub(super) fn import_part(
    part: &Module,
    composed: &mut Module,
    prelude: &PreludeItems,
    prefix: &str,
) -> Result<HashMap<String, Item>> {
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
        diagnostic_filters: HashMap::new(),
    };
    // A predeclared type (`modf`'s result) is found by its key when an expression's type is
    // resolved, never through a handle the import would follow.
    for &predeclared in part.special_types.predeclared_types.values() {
        importer.import_type(predeclared)?;
    }

    // Only named items are the part's to name; an unnamed one (an array type) is imported by
    // what refers to it.
    let mut own_items = HashMap::new();
    for (handle, item) in part.types.iter() {
        if let Some(name) = own_name(&item.name, &prelude.types)
            && !importer.is_predeclared(handle)
        {
            own_items.insert(name.clone(), Item::Type(importer.import_type(handle)?));
        }
    }
    for (handle, item) in part.constants.iter() {
        if let Some(name) = own_name(&item.name, &prelude.constants) {
            own_items.insert(
                name.clone(),
                Item::Constant(importer.import_constant(handle)?),
            );
        }
    }
    for (handle, item) in part.overrides.iter() {
        if let Some(name) = own_name(&item.name, &prelude.overrides) {
            own_items.insert(
                name.clone(),
                Item::Override(importer.import_override(handle)?),
            );
        }
    }
    for (handle, item) in part.global_variables.iter() {
        if let Some(name) = own_name(&item.name, &prelude.globals) {
            own_items.insert(name.clone(), Item::Global(importer.import_global(handle)?));
        }
    }
    for (handle, item) in part.functions.iter() {
        if let Some(name) = own_name(&item.name, &prelude.functions) {
            own_items.insert(
                name.clone(),
                Item::Function(importer.import_function(handle)?),
            );
        }
    }
    Ok(own_items)
}

/// `name`, unless the prelude declares it: the part was parsed with the prelude after it.
fn own_name<'a, T>(
    name: &'a Option<String>,
    prelude_items: &HashMap<String, Handle<T>>,
) -> Option<&'a String> {
    name.as_ref()
        .filter(|name| !prelude_items.contains_key(*name))
}

fn prelude_handle<T>(
    items: &HashMap<String, Handle<T>>,
    name: &Option<String>,
) -> Option<Handle<T>> {
    items.get(name.as_ref()?).copied()
}

/// Imports a part's items into the composed module, each once, and returns its handle there.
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
    diagnostic_filters: HashMap<Handle<DiagnosticFilterNode>, Handle<DiagnosticFilterNode>>,
}

/// Where an expression lives: a function's expressions refer to their own arena, which is
/// copied whole, so only the module's are remapped.
#[derive(Clone, Copy)]
enum Scope {
    Module,
    Function,
}

impl Importer<'_> {
    fn import_type(&mut self, handle: Handle<Type>) -> Result<Handle<Type>> {
        if let Some(&imported) = self.types.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Type { name, inner } = &part.types[handle];
        let imported = if let Some(prelude) = prelude_handle(&self.prelude.types, name) {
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
                    let inner = self.import_type_inner(inner)?;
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
            self.verify_no_ray_tracing_or_external_texture(handle)?;
            let inner = self.import_type_inner(inner)?;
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

    fn verify_no_ray_tracing_or_external_texture(&self, handle: Handle<Type>) -> Result<()> {
        let SpecialTypes {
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

    fn import_type_inner(&mut self, inner: &TypeInner) -> Result<TypeInner> {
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
                base: self.import_type(*base)?,
                space: *space,
            },
            TypeInner::Array { base, size, stride } => TypeInner::Array {
                base: self.import_type(*base)?,
                size: self.import_array_size(*size)?,
                stride: *stride,
            },
            TypeInner::BindingArray { base, size } => TypeInner::BindingArray {
                base: self.import_type(*base)?,
                size: self.import_array_size(*size)?,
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
                            ty: self.import_type(*ty)?,
                            binding: binding.clone(),
                            offset: *offset,
                        })
                    })
                    .collect::<Result<_>>()?,
                span: *span,
            },
        })
    }

    fn import_array_size(&mut self, size: ArraySize) -> Result<ArraySize> {
        Ok(match size {
            ArraySize::Constant(_) | ArraySize::Dynamic => size,
            ArraySize::Pending(item) => ArraySize::Pending(self.import_override(item)?),
        })
    }

    fn import_constant(&mut self, handle: Handle<Constant>) -> Result<Handle<Constant>> {
        if let Some(&imported) = self.constants.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Constant { name, ty, init } = &part.constants[handle];
        let imported = match prelude_handle(&self.prelude.constants, name) {
            Some(prelude) => prelude,
            None => {
                let constant = Constant {
                    name: self.renamed(name),
                    ty: self.import_type(*ty)?,
                    init: self.import_global_expression(*init)?,
                };
                self.composed
                    .constants
                    .append(constant, part.constants.get_span(handle))
            }
        };
        self.constants.insert(handle, imported);
        Ok(imported)
    }

    fn import_override(&mut self, handle: Handle<Override>) -> Result<Handle<Override>> {
        if let Some(&imported) = self.overrides.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let Override { name, id, ty, init } = &part.overrides[handle];
        let imported = match prelude_handle(&self.prelude.overrides, name) {
            Some(prelude) => prelude,
            None => {
                let item = Override {
                    name: self.renamed(name),
                    id: *id,
                    ty: self.import_type(*ty)?,
                    init: init
                        .map(|init| self.import_global_expression(init))
                        .transpose()?,
                };
                self.composed
                    .overrides
                    .append(item, part.overrides.get_span(handle))
            }
        };
        self.overrides.insert(handle, imported);
        Ok(imported)
    }

    fn import_global(&mut self, handle: Handle<GlobalVariable>) -> Result<Handle<GlobalVariable>> {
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
        let imported = match prelude_handle(&self.prelude.globals, name) {
            Some(prelude) => prelude,
            None => {
                let global = GlobalVariable {
                    name: self.renamed(name),
                    space: *space,
                    binding: *binding,
                    ty: self.import_type(*ty)?,
                    init: init
                        .map(|init| self.import_global_expression(init))
                        .transpose()?,
                    memory_decorations: *memory_decorations,
                };
                self.composed
                    .global_variables
                    .append(global, part.global_variables.get_span(handle))
            }
        };
        self.globals.insert(handle, imported);
        Ok(imported)
    }

    fn import_global_expression(
        &mut self,
        handle: Handle<Expression>,
    ) -> Result<Handle<Expression>> {
        if let Some(&imported) = self.global_expressions.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let expression = self.remap_expression(&part.global_expressions[handle], Scope::Module)?;
        let imported = self
            .composed
            .global_expressions
            .append(expression, part.global_expressions.get_span(handle));
        self.global_expressions.insert(handle, imported);
        Ok(imported)
    }

    fn import_function(&mut self, handle: Handle<Function>) -> Result<Handle<Function>> {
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
        if let Some(prelude) = prelude_handle(&self.prelude.functions, name) {
            self.functions.insert(handle, prelude);
            return Ok(prelude);
        }

        let arguments = arguments
            .iter()
            .map(|FunctionArgument { name, ty, binding }| {
                Ok(FunctionArgument {
                    name: self.renamed(name),
                    ty: self.import_type(*ty)?,
                    binding: binding.clone(),
                })
            })
            .collect::<Result<_>>()?;
        let result = match result {
            Some(FunctionResult { ty, binding }) => Some(FunctionResult {
                ty: self.import_type(*ty)?,
                binding: binding.clone(),
            }),
            None => None,
        };
        let mut imported_locals = Arena::new();
        for (local, LocalVariable { name, ty, init }) in local_variables.iter() {
            let local_variable = LocalVariable {
                name: self.renamed(name),
                ty: self.import_type(*ty)?,
                init: *init,
            };
            imported_locals.append(local_variable, local_variables.get_span(local));
        }
        let mut imported_expressions = Arena::new();
        for (expression_handle, expression) in expressions.iter() {
            let expression = self.remap_expression(expression, Scope::Function)?;
            imported_expressions.append(expression, expressions.get_span(expression_handle));
        }
        let mut body = body.clone();
        self.remap_block(&mut body)?;

        let function = Function {
            name: self.renamed(name),
            arguments,
            result,
            local_variables: imported_locals,
            expressions: imported_expressions,
            named_expressions: named_expressions
                .iter()
                .map(|(expression, name)| (*expression, format!("{}{name}", self.prefix)))
                .collect(),
            body,
            diagnostic_filter_leaf: diagnostic_filter_leaf
                .map(|filter| self.import_diagnostic_filter(filter))
                .transpose()?,
        };
        let imported = self
            .composed
            .functions
            .append(function, part.functions.get_span(handle));
        self.functions.insert(handle, imported);
        Ok(imported)
    }

    fn import_diagnostic_filter(
        &mut self,
        handle: Handle<DiagnosticFilterNode>,
    ) -> Result<Handle<DiagnosticFilterNode>> {
        if let Some(&imported) = self.diagnostic_filters.get(&handle) {
            return Ok(imported);
        }
        let part = self.part;
        let DiagnosticFilterNode { inner, parent } = &part.diagnostic_filters[handle];
        let node = DiagnosticFilterNode {
            inner: inner.clone(),
            parent: parent
                .map(|parent| self.import_diagnostic_filter(parent))
                .transpose()?,
        };
        let imported = self
            .composed
            .diagnostic_filters
            .append(node, part.diagnostic_filters.get_span(handle));
        self.diagnostic_filters.insert(handle, imported);
        Ok(imported)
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
                } => *function = self.import_function(*function)?,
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
            Expression::Constant(constant) => *constant = self.import_constant(*constant)?,
            Expression::Override(item) => *item = self.import_override(*item)?,
            Expression::ZeroValue(ty)
            | Expression::AtomicResult { ty, comparison: _ }
            | Expression::WorkGroupUniformLoadResult { ty }
            | Expression::SubgroupOperationResult { ty } => *ty = self.import_type(*ty)?,
            Expression::GlobalVariable(global) => *global = self.import_global(*global)?,
            Expression::CallResult(function) => *function = self.import_function(*function)?,
            Expression::Compose { ty, components } => {
                *ty = self.import_type(*ty)?;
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
            Scope::Module => *operand = self.import_global_expression(*operand)?,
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
        name.as_ref().map(|name| format!("{}{name}", self.prefix))
    }

    fn is_predeclared(&self, handle: Handle<Type>) -> bool {
        (self.part.special_types.predeclared_types.values())
            .any(|predeclared| *predeclared == handle)
    }
}
