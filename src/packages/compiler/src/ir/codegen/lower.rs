//! `Lower` for the IrNodes whose lowering has logic of its own, and for the
//! sources. The others derive it (`#[hir_node(op = OpX)]`).

use super::*;
use crate::hir_graph::DataOutputNode;
use crate::pin::{InputPin as GraphInputPin, PinKind};
use runtime::operations::wgpu;
use runtime::operations::{CallRate, FixedRate, MinRate};
use runtime::{Placeholder, UiNodePath, attached_to_ui_node};
use slots::{ClockRole, Narrowing, SlotType, Table, ValueType};
use utils::unsupported_error;

impl Lower for HirRenderPass {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let pipeline = codegen.lower_pin(&self.pipeline)?;
        let operation = OpRenderPass {
            bindings: codegen.codegen_bindings(pipeline.from, &self.bindings)?,
            pipeline,
            depth_stencil_attachment: codegen.lower_optional_pin(&self.depth_stencil_attachment)?,
            color_attachments: self
                .color_attachments
                .iter()
                .map(|slot| codegen.lower_pin(&slot.attachment))
                .collect::<Result<_>>()?,
            vertex_buffers: codegen.lower_pins(&self.vertex_buffers)?,
            index_buffer: codegen.lower_optional_pin(&self.index_buffer)?,
            vertex_start: codegen.lower_optional_pin(&self.vertex_start)?,
            vertex_end: codegen.lower_optional_pin(&self.vertex_end)?,
            instance_start: codegen.lower_optional_pin(&self.instance_start)?,
            instance_end: codegen.lower_optional_pin(&self.instance_end)?,
        };
        Ok(codegen.add_operation(
            Operation::RenderPass(Box::new(operation)),
            self.label.clone(),
        ))
    }
}

impl Lower for HirComputePass {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let pipeline = codegen.lower_pin(&self.pipeline)?;
        let operation = OpComputePass {
            bindings: codegen.codegen_bindings(pipeline.from, &self.bindings)?,
            pipeline,
            invocation_count_x: codegen.lower_pin(&self.invocation_count_x)?,
            invocation_count_y: codegen.lower_optional_pin(&self.invocation_count_y)?,
            invocation_count_z: codegen.lower_optional_pin(&self.invocation_count_z)?,
            workgroup_size: self.workgroup_size,
            workgroups_past_limit: self.workgroups_past_limit,
        };
        Ok(codegen.add_operation(
            Operation::ComputePass(Box::new(operation)),
            self.label.clone(),
        ))
    }
}

impl Lower for HirRenderPipeline {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpRenderPipeline {
            vertex_shader: codegen.lower_pin(&self.vertex_shader)?,
            fragment_shader: codegen.lower_pin(&self.fragment_shader)?,
            primitive: self.primitive,
            color_targets: (self.color_targets.iter())
                .map(|target| {
                    Ok(ColorTargetDesc {
                        format: target.format.lower(codegen)?,
                        blend: target.blend,
                        write_mask: target.write_mask,
                    })
                })
                .collect::<Result<_>>()?,
            depth_stencil: self.depth_stencil_state.clone(),
            bind_group_layouts: codegen.codegen_pipeline_layouts(&self.bind_group_layouts)?,
            vertex_buffer_layouts: self.vertex_buffer_layouts.clone(),
        };
        Ok(codegen.add_operation(Operation::RenderPipeline(operation), self.label.clone()))
    }
}

impl Lower for HirComputePipeline {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpComputePipeline {
            compute_shader: codegen.lower_pin(&self.compute_shader)?,
            bind_group_layouts: codegen.codegen_pipeline_layouts(&self.bind_group_layouts)?,
        };
        Ok(codegen.add_operation(Operation::ComputePipeline(operation), self.label.clone()))
    }
}

impl Lower for HirStateWriteDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let seed_arguments = codegen.declare_state(&self.state, &self.seed_arguments)?;
        if !codegen.written_states.insert(self.state.id) {
            return Err(internal_error!(
                "the state {:?} is written twice in one graph: a state has one writer",
                self.state.id
            ));
        }
        let operation = OpStateWrite {
            id: self.state.id,
            next: codegen.lower_untyped_pin(&self.next)?,
            seed_arguments,
        };
        // TODO(Feedback) maybe nice to show the state id in the label?
        Ok(codegen.add_operation(Operation::StateWrite(operation), None))
    }
}

impl Lower for HirStateReadDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let seed_arguments = codegen.declare_state(&self.state, &self.seed_arguments)?;
        let operation = OpStateRead {
            id: self.state.id,
            steps_ago: codegen.lower_pin(&self.steps_ago)?,
            seed_arguments,
            roles: codegen.forwarded_roles(&self.role_inputs, &[&self.state.seed])?,
        };
        Ok(codegen.add_operation(Operation::StateRead(operation), None))
    }
}

impl Lower for HirUniformBuffer {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        // `new` built one value pin per shader-block field, in field order.
        let uniforms = self
            .uniforms
            .iter()
            .zip(&self.layout.fields)
            .map(|(pin, field)| {
                if field.taken_value_type != field.stored.value_type() {
                    return Err(internal_error!(
                        "the uniform field '{}' takes a {:?} it stores as a {:?}, which nothing converted (`convert_uniform_fields`)",
                        field.name,
                        field.taken_value_type,
                        field.stored
                    ));
                }
                Ok(Uniform {
                    name: field.name.clone(),
                    offset_in_bytes: field.offset,
                    value: codegen.lower_untyped_pin(pin)?,
                    field: EncodedField::new(field.stored)?,
                    narrowing: Narrowing::for_role(field.role.as_ref()),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let operation = OpUniformBuffer {
            size_in_bytes: self.layout.size,
            uniforms,
        };
        Ok(codegen.add_operation(Operation::UniformBuffer(operation), self.label.clone()))
    }
}

impl Lower for HirUninitializedImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpUninitializedImage {
            stored: self.stored.lower(codegen)?,
            // What it feeds grants it more (`grant_storage_usage`).
            extra_usage: wgpu::TextureUsages::empty(),
            size: codegen.lower_pin(&self.size)?,
        };
        Ok(codegen.add_operation(Operation::UninitializedImage(operation), self.label.clone()))
    }
}

impl Lower for HirFlatImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpFlatImage {
            value: codegen.lower_untyped_pin(&self.value)?,
            size: codegen.lower_pin(&self.size)?,
            stored: self.stored,
        };
        Ok(codegen.add_operation(Operation::FlatImage(operation), self.label.clone()))
    }
}

impl Lower for HirDownmixColumns {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpDownmix {
            columns: codegen.lower_pins(&self.columns)?,
        };
        Ok(codegen.add_operation(Operation::Downmix(operation), self.label.clone()))
    }
}

impl Lower for HirMathExpression {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpMathExpression {
            segments: bake_template(&self.expression, &pin_names(&self.named_inputs))?,
            inputs: codegen.lower_pins(&self.named_inputs)?,
        };
        Ok(codegen.add_operation(
            Operation::MathExpression(operation),
            Some(
                self.label
                    .clone()
                    .unwrap_or_else(|| self.expression.clone()),
            ),
        ))
    }
}

impl Lower for HirTextTemplate {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpTextTemplate {
            segments: bake_template(&self.template, &pin_names(&self.named_inputs))?,
            inputs: codegen.lower_pins(&self.named_inputs)?,
        };
        Ok(codegen.add_operation(
            Operation::TextTemplate(operation),
            Some(self.label.clone().unwrap_or_else(|| self.template.clone())),
        ))
    }
}

/// What it is given: nothing runs.
impl Lower for HirStored {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(GeneratedNode::Operand(codegen.resolve_pin(&self.image)?))
    }
}

impl Lower for HirImageSize {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let image = self.image.pin_type().into_data_type()?;
        if !image.is_image() {
            return Err(internal_error!(
                "ImageSize expects an image or depth texture, got {image:?}"
            ));
        }
        let operation = OpImageSize {
            image: InputPin::new(codegen.resolve_pin(&self.image)?),
        };
        Ok(codegen.add_operation(Operation::ImageSize(operation), self.label.clone()))
    }
}

impl Lower for HirConvertDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        verify_value_type_step(
            &self.input.pin_type().into_data_type()?,
            &self.to,
            self.conversion.value.value_type_step.as_ref(),
        )?;
        let operation = OpConvert {
            input: codegen.lower_untyped_pin(&self.input)?,
            to: self.to.clone(),
            conversion: self.conversion.clone(),
        };
        Ok(codegen.add_operation(Operation::Convert(operation), None))
    }
}

impl Lower for HirSwitcher {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let clips = (self.clips().iter())
            .map(|clip| {
                Ok(Clip {
                    key: clip.key,
                    scene: codegen.link_body(&clip.scene)?,
                    while_hidden: clip.while_hidden,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // The transition takes the two images it blends and how far along it is, so unlike a
        // clip it is a *parameterized* unit.
        let transition = match self.transition()? {
            Some(transition) => Some(Transition {
                function: codegen.link_body(transition.body)?,
                duration: codegen.lower_pin(transition.duration)?,
            }),
            None => None,
        };
        let mut clock_pin = |role| -> Result<_> { codegen.resolve_pin(self.clock_input(role)?) };
        let clock = ReceivedClock {
            current_time: InputPin::new(clock_pin(ClockRole::CurrentTime)?),
            frame_delta: InputPin::new(clock_pin(ClockRole::FrameDelta)?),
            frame_rate: InputPin::new(clock_pin(ClockRole::FrameRate)?),
            time_jump: InputPin::new(clock_pin(ClockRole::TimeJump)?),
        };
        let operation = OpSwitcher {
            call_site: self.call_site.clone(),
            selection: codegen.lower_pin(&self.selection)?,
            columns: self.columns().to_vec(),
            clips,
            transition,
            transparent_fill: codegen.link_body(self.transparent_fill())?,
            clock,
            roles: codegen.forwarded_roles(self.role_inputs(), &self.bodies())?,
        };
        Ok(codegen.add_operation(Operation::Switcher(operation), self.label.clone()))
    }
}

/// Outputs the Table, a Bundle of one column per schema entry (lowered to
/// one operand per column).
impl Lower for HirParseCsv {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpParseCsv {
            bytes: codegen.lower_pin(&self.bytes)?,
            schema: self.schema().to_vec(),
        };
        Ok(codegen.add_operation(Operation::ParseCsv(operation), self.label.clone()))
    }
}

/// Outputs the Table, a Bundle of one column per schema entry (lowered to
/// one operand per column).
impl Lower for HirReadTable {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpReadTable {
            source: self.source().clone(),
            schema: self.schema().to_vec(),
        };
        Ok(codegen.add_operation(Operation::ReadTable(operation), self.label.clone()))
    }
}

impl Lower for HirPackRows {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpPackRows {
            columns: (self.columns.iter())
                .map(|packed| {
                    Ok(PackedColumn {
                        column: InputPin::new(codegen.lower_untyped_pin(&packed.column)?.from),
                        packed: packed.packed,
                    })
                })
                .collect::<Result<_>>()?,
            space: (self.space.as_ref())
                .map(|space| codegen.lower_pin(space))
                .transpose()?,
        };
        Ok(codegen.add_operation(Operation::PackRows(operation), self.label.clone()))
    }
}

impl Lower for HirKeepFirstElements {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpKeepFirstElements {
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
            count: codegen.lower_pin(&self.count)?,
        };
        Ok(codegen.add_operation(Operation::KeepFirstElements(operation), self.label.clone()))
    }
}

impl Lower for HirElementCount {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpElementCount {
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
        };
        Ok(codegen.add_operation(Operation::ElementCount(operation), self.label.clone()))
    }
}

impl Lower for HirGatherElements {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpGatherElements {
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
            indices: codegen.lower_pin(&self.indices)?,
        };
        Ok(codegen.add_operation(Operation::GatherElements(operation), self.label.clone()))
    }
}

impl Lower for HirSortByKeys {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpSortByKeys {
            keys: self
                .keys
                .iter()
                .map(|word| {
                    Ok(SortKeyWord {
                        key: codegen.lower_pin(&word.key)?,
                        bits: word.bits,
                        output: word.output,
                    })
                })
                .collect::<Result<_>>()?,
            values: codegen.lower_pin(&self.values)?,
        };
        Ok(codegen.add_operation(Operation::SortByKeys(operation), self.label.clone()))
    }
}

impl Lower for HirGrowBuffer {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpGrowBuffer {
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
            capacity: codegen.lower_pin(&self.capacity)?,
        };
        Ok(codegen.add_operation(Operation::GrowBuffer(operation), self.label.clone()))
    }
}

impl Lower for HirUninitializedBuffer {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpUninitializedBuffer {
            element: self.element,
            length: self.length.lower(codegen)?,
        };
        Ok(codegen.add_operation(
            Operation::UninitializedBuffer(operation),
            self.label.clone(),
        ))
    }
}

impl Lower for HirZeroedBuffer {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpZeroedBuffer {
            element: self.element,
            length: self.length.lower(codegen)?,
        };
        Ok(codegen.add_operation(Operation::ZeroedBuffer(operation), self.label.clone()))
    }
}

/// Each column of the Table passes the operand of its part, named by its
/// id: any of them may be the key.
impl Lower for HirSortOrder {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let parts = codegen.resolve_input_parts(&self.table)?;
        let columns = self
            .table_type()
            .columns()
            .map(|column| {
                Ok(NamedColumn {
                    id: column.id.to_string(),
                    column: InputPin::new(column_part(self.table_type(), &parts, column)?),
                })
            })
            .collect::<Result<_>>()?;
        let operation = OpSortOrder {
            columns,
            key: codegen.lower_pin(&self.key)?,
            descending: codegen.lower_pin(&self.descending)?,
            runs: self.runs(),
        };
        Ok(codegen.add_operation(Operation::SortOrder(operation), self.label.clone()))
    }
}

/// Each Table passes the operand of its first column, which counts its
/// rows, and of its element ids when it has them.
impl Lower for HirPairRows {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let mut tables = Vec::new();
        for (pin, table) in self.tables.iter().zip(self.table_types()) {
            let parts = codegen.resolve_input_parts(pin)?;
            let counted = table
                .columns()
                .next()
                .with_internal_context(|| format!("the Table '{}' has no column", pin.name))?;
            let element_ids = table
                .element_id_column()
                .map(|ids| column_part(table, &parts, ids))
                .transpose()?;
            tables.push(RowTable {
                wired_into: pin.name.clone(),
                counted: InputPin::new(column_part(table, &parts, counted)?),
                element_ids: element_ids.map(InputPin::new),
            });
        }
        let operation = OpPairRows { tables };
        Ok(codegen.add_operation(Operation::PairRows(operation), self.label.clone()))
    }
}

/// The operand of the column `column` among `parts`, those of a Table of
/// `table`.
fn column_part(table: &Table, parts: &[Operand], column: &slots::Member) -> Result<Operand> {
    parts
        .get(table.leaf_of(column)?)
        .copied()
        .with_internal_context(|| format!("the column `{}` has no operand", column.id))
}

impl Lower for HirConvertImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let fitted = match &self.fitted {
            Some(fitted) => Some(FitTo {
                target_size: codegen.lower_pin(&fitted.target_size)?,
                behaviour: fitted.behaviour,
            }),
            None => None,
        };
        let operation = OpConvertImage {
            image: codegen.lower_pin(&self.image)?,
            target: codegen.lower_pin(&self.target)?,
            also_accepted: self.also_accepted.clone(),
            losses: self.losses,
            fitted,
            runtime_clamp_warning: self.runtime_clamp_warning.clone(),
        };
        Ok(codegen.add_operation(Operation::ConvertImage(operation), self.label.clone()))
    }
}

impl Lower for HirMipmapped {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let conversion = match &self.conversion {
            Some(conversion) => Some(MipConversion {
                target: codegen.lower_pin(&conversion.target)?,
                also_accepted: conversion.also_accepted.clone(),
                losses: conversion.losses,
            }),
            None => None,
        };
        let operation = OpMipmapped {
            image: codegen.lower_pin(&self.image)?,
            conversion,
            runtime_clamp_warning: self.runtime_clamp_warning.clone(),
        };
        Ok(codegen.add_operation(Operation::Mipmapped(operation), self.label.clone()))
    }
}

impl Lower for HirColumnsToImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let columns = codegen
            .resolve_input_parts(&self.columns)?
            .into_iter()
            .map(|from| UntypedInputPin { from })
            .collect();
        let operation = OpColumnsToImage { columns };
        Ok(codegen.add_operation(Operation::ColumnsToImage(operation), self.label.clone()))
    }
}

impl Lower for HirCall {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let compiled = self.compiled_callee(codegen)?;
        // A Bundle argument passes one parameter per part.
        let mut arguments = Vec::new();
        for pin in self.arguments() {
            arguments.extend(
                codegen
                    .resolve_input_parts(pin)?
                    .into_iter()
                    .map(|from| UntypedInputPin { from }),
            );
        }
        self.note_placement(codegen)?;
        let operation = OpCall {
            function: codegen.builder.link(&compiled.executable),
            arguments,
            call_site: self.call_site.clone(),
            rate: self.rate_pins().lower(codegen)?,
        };
        Ok(codegen.add_operation(Operation::Call(operation), Some(self.label.clone())))
    }
}

impl HirCall {
    /// Its callee compiled, checked against what it is called with, its
    /// warnings added to the unit's - each, like its errors, the UiNode's
    /// that placed the call.
    fn compiled_callee<'a>(&'a self, codegen: &mut Codegen<'_>) -> Result<&'a crate::Compiled> {
        let compiled = self
            .callee()
            .compiled()
            .map_err(|error| self.at_node(error))?;
        self.verify_executable_matches(&compiled.executable)?;
        codegen.warnings.extend(
            compiled
                .warnings
                .iter()
                .map(|warning| self.at_node(warning.clone())),
        );
        Ok(compiled)
    }

    /// The roles its callee, compiled, reads beyond what it passes: those of its arguments its
    /// compile widened - an audio window a callee of its hears longer -, as read, then those past
    /// its arguments, in the order it reads them: its interface lists the roles known before its
    /// callee compiles, not those its compile adds - the render size of a bake decided where a
    /// function crossing it is composed. A role whose value is a Bundle is its first part's
    /// parameter alone: passing it passes them all. A parameter past them playing no role is our
    /// bug.
    pub(super) fn unpassed_roles_read(&self) -> Result<Vec<InheritedRole>> {
        let parameters = &self
            .callee()
            .compiled()?
            .executable
            .entry_function()
            .code
            .parameters;
        let mut widened_roles = Vec::new();
        let mut passed = 0;
        for pin in self.arguments() {
            if let Some(passing) = pin.role.as_ref().and_then(Role::inherited)
                && let Some(read) = parameters.get(&passed).and_then(Parameter::inherited_role)
                && let Some(widened) = widened(passing, read)
            {
                widened_roles.push(widened);
            }
            passed += leaf_data_types(&pin.pin_type().into_data_type()?).len();
        }
        let past = roles_read_past(parameters, passed, || format!("the call '{}'", self.label))?;
        Ok([widened_roles, past].concat())
    }

    /// Notes its call site, if a UiNode placed it: one site placing two calls
    /// in one function would give them one state, a bug.
    fn note_placement(&self, codegen: &mut Codegen<'_>) -> Result<()> {
        if let Some(site) = &self.call_site
            && !codegen.placed_calls.insert(site.clone())
        {
            return Err(internal_error!(
                "the call site {site} placed two calls in one function: their states would be one"
            ));
        }
        Ok(())
    }

    /// `error`, of its callee, as the error of the UiNode that placed the call:
    /// what a UI points at.
    pub(crate) fn at_node(&self, error: Error) -> Error {
        attached_to_ui_node(
            error.context(format!("the node '{}'", self.label)),
            self.call_site.as_ref().map(UiNodePath::outermost),
        )
    }

    /// `executable`'s entry reads each parameter as the argument part at its
    /// index is typed, and returns what the call outputs, part by part: the
    /// signature and the executable its callee compiled to agree. A Bundle slot
    /// is one parameter or output per part (`SlotType::leaves`).
    fn verify_executable_matches(&self, executable: &Executable) -> Result<()> {
        let entry = executable.entry_function();
        let arguments = (self.arguments().iter())
            .map(|pin| Ok(leaf_data_types(&pin.pin_type().into_data_type()?)))
            .collect::<Result<Vec<_>>>()?
            .concat();
        for (index, parameter) in &entry.code.parameters {
            let data_type = &parameter.data_type;
            let argument = arguments.get(*index);
            if argument != Some(data_type) {
                return Err(internal_error!(
                    "the call '{}' reads its parameter {index} as {data_type:?}, but its argument there is {argument:?}",
                    self.label
                ));
            }
        }
        let outputs: Vec<(String, DataType)> = self
            .output_pin_specs()
            .into_iter()
            .map(|spec| {
                Ok(leaf_data_types(&spec.pin_type.into_data_type()?)
                    .into_iter()
                    .map(|data_type| (spec.name.clone(), data_type))
                    .collect::<Vec<_>>())
            })
            .collect::<Result<Vec<_>>>()?
            .concat();
        if outputs.len() != entry.code.outputs.len() {
            return Err(internal_error!(
                "the call '{}' has {} output parts, but its function returns {}",
                self.label,
                outputs.len(),
                entry.code.outputs.len()
            ));
        }
        for ((name, data_type), returned) in outputs.iter().zip(&entry.code.outputs) {
            // An image carries its encoding, so one of a subtype is one of
            // the type declared - but no `Color` is declared `Radiance`,
            // which its caller would show tonemapped.
            let is_optional =
                |data_type: &DataType| data_type.as_slot().is_some_and(SlotType::is_optional);
            let color_value_type = |data_type: &DataType| {
                data_type
                    .as_slot()
                    .and_then(SlotType::as_leaf)
                    .map(|leaf| *leaf.value_type())
                    .filter(ValueType::is_color)
            };
            let is_image_of_a_subtype = data_type.is_image()
                && returned.data_type.connects_as_is(data_type)
                && is_optional(data_type) == is_optional(&returned.data_type)
                && !matches!(
                    (color_value_type(data_type), color_value_type(&returned.data_type)),
                    (Some(declared), Some(returned)) if declared != returned
                );
            if !data_type.connects_as_is(&returned.data_type) && !is_image_of_a_subtype {
                return Err(internal_error!(
                    "the call '{}' outputs {data_type:?} in '{name}', but its function returns {:?} there",
                    self.label,
                    returned.data_type
                ));
            }
        }
        Ok(())
    }
}

/// Its call's callee checked and linked as a call's, then called per row:
/// each argument reading rows passes the operand of its column, the tables
/// they read told apart by their parts, so two arguments wired from one
/// Table read one row of it.
impl Lower for HirForEachRow {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let mut call = self.call.clone();
        call.label = self.label.clone();
        let compiled = call.compiled_callee(codegen)?;
        if compiled.executable.functions().any(|(_, function)| {
            function
                .code
                .operations
                .iter()
                .any(Operation::records_gpu_work)
        }) {
            return Err(call.at_node(
                unsupported_error!("a scene working on the GPU called on each row")
                    .fix("pick a scene computing on the CPU"),
            ));
        }
        let mut arguments = Vec::new();
        let mut tables: Vec<(Vec<Operand>, RowTable)> = Vec::new();
        for argument in self.arguments() {
            let parts = codegen.resolve_input_parts(&argument.pin)?;
            let Some(read) = argument.row_source else {
                arguments.extend(
                    parts
                        .into_iter()
                        .map(|from| RowArgument::Shared(UntypedInputPin { from })),
                );
                continue;
            };
            let part = |leaf: usize| {
                parts
                    .get(leaf)
                    .copied()
                    .map(InputPin::new)
                    .with_internal_context(|| {
                        format!("the column read per row is part {leaf} of {}", parts.len())
                    })
            };
            let column = part(read.column_leaf)?;
            let table = match tables.iter().position(|(read, _)| *read == parts) {
                Some(table) => table,
                None => {
                    let element_ids = read.element_ids_leaf.map(part).transpose()?;
                    tables.push((
                        parts.clone(),
                        RowTable {
                            wired_into: argument.pin.name.clone(),
                            counted: column,
                            element_ids,
                        },
                    ));
                    tables.len() - 1
                }
            };
            arguments.push(RowArgument::Row { table, column });
        }
        call.note_placement(codegen)?;
        let operation = OpForEachRow {
            body: codegen.builder.link(&compiled.executable),
            arguments,
            tables: tables.into_iter().map(|(_, table)| table).collect(),
            columns: self.columns().iter().map(|column| column.held).collect(),
            call_site: call.call_site.clone(),
        };
        Ok(codegen.add_operation(Operation::ForEachRow(operation), Some(call.label.clone())))
    }
}

impl Lower for HirMatchOption {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let some = codegen.link_body(self.some())?;
        let none = codegen.link_body(self.none())?;
        let operation = OpMatchOption {
            option: codegen
                .resolve_input_parts(&self.option)?
                .into_iter()
                .map(|from| UntypedInputPin { from })
                .collect(),
            some,
            none,
            placeholder_while_pending: Placeholder::of_data_type(&self.data_type()),
            roles: codegen.forwarded_roles(&self.role_inputs, &[self.some(), self.none()])?,
        };
        Ok(codegen.add_operation(Operation::MatchOption(operation), self.label.clone()))
    }
}

/// Its members' parts, one after the other: nothing runs.
impl Lower for HirBundle {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let mut parts = Vec::new();
        for member in &self.members {
            parts.extend(codegen.resolve_input_parts(member)?);
        }
        Ok(GeneratedNode::Parts(parts.into()))
    }
}

/// The parts of its member among those of the Bundle it reads: nothing runs.
impl Lower for HirBundleMember {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let parts = codegen.resolve_input_parts(&self.bundle)?;
        let Some(SlotType::Bundle { bundle, .. }) = self.bundle.pin_type().as_data_slot().cloned()
        else {
            return Err(internal_error!(
                "a Bundle member is read out of a {}",
                self.bundle.pin_type()
            ));
        };
        let member = self.member();
        let parts = bundle
            .leaf_range(&member.id)
            .and_then(|range| parts.get(range))
            .internal_context("a Bundle member's parts out of its Bundle's")?;
        Ok(match (&member.slot_type, parts) {
            (SlotType::Leaf(_), [operand]) => GeneratedNode::Operand(*operand),
            _ => GeneratedNode::Parts(parts.into()),
        })
    }
}

/// Lowers to nothing: its consumer spliced it into its own shader when it expanded. An operand,
/// lowered only once referenced, and only another `HirValueFunction` reads one
/// (`verify_value_functions_stay_in_their_unit`), so it is never lowered. It stays in the graph,
/// whose IrNodes are addressed by their index.
impl Lower for HirValueFunction {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, _codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Err(internal_error!(
            "a ValueFunction read once expanded, by another IrNode than a ValueFunction"
        ))
    }
}

impl Lower for HirCapturedFunction {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, _codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Err(internal_error!(
            "a captured function read once expanded, by another IrNode than a ValueFunction"
        ))
    }
}

impl Lower for HirConstantDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(GeneratedNode::Operand(
            codegen.out.code.add_constant(self.value.clone()),
        ))
    }
}

impl Lower for HirStoredReadDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        // Two IrNodes reading one value in one unit is our bug: a producer
        // fans out to many consumers, and a graph hands out one read per key
        // (`HirGraph::stored_read`). Across units it is legitimate - each has
        // its own function - so this only checks within one.
        if (codegen.out.code.stored_reads.iter()).any(|read| read.key == self.read.key) {
            return Err(internal_error!(
                "the value {} is read twice in one compilation unit",
                self.read.key
            ));
        }
        Ok(GeneratedNode::Operand(
            codegen.out.code.add_stored_read((*self.read).clone()),
        ))
    }
}

/// This unit's parameter, which the container supplies per call
/// (`Operand::Parameter`). See `85-IrGraph and OpList.md`.
impl Lower for HirParameterDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        codegen.lower_parameter(
            self.index,
            self.pin_type.data()?,
            self.role.as_ref(),
            self.name.as_deref(),
        )
    }
}

fn pin_names<K: PinKind>(pins: &[GraphInputPin<K>]) -> Vec<&str> {
    pins.iter().map(|pin| pin.name.as_str()).collect()
}

impl RatePins {
    /// Its rate, and the parts of the caller's clock its rate reads.
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<CallRate> {
        Ok(match self {
            RatePins::EveryFrame => CallRate::EveryFrame,
            RatePins::Min {
                rate,
                floor,
                max_substeps_per_frame,
                current_time,
                frame_delta,
                frame_rate,
                time_jump,
            } => CallRate::Min(MinRate {
                rate: codegen.lower_pin(rate)?,
                floor: codegen.lower_optional_pin(floor)?,
                max_substeps_per_frame: *max_substeps_per_frame,
                current_time: codegen.lower_pin(current_time)?,
                frame_delta: codegen.lower_pin(frame_delta)?,
                frame_rate: codegen.lower_pin(frame_rate)?,
                time_jump: codegen.lower_pin(time_jump)?,
            }),
            RatePins::Fixed {
                rate,
                max_ticks_per_frame,
                current_time,
                time_jump,
            } => CallRate::Fixed(FixedRate {
                rate: codegen.lower_pin(rate)?,
                max_ticks_per_frame: *max_ticks_per_frame,
                current_time: codegen.lower_pin(current_time)?,
                time_jump: codegen.lower_pin(time_jump)?,
            }),
        })
    }
}

impl Lower for HirReadBack {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let data = codegen
            .resolve_input_parts(&self.data)?
            .into_iter()
            .map(|from| UntypedInputPin { from })
            .collect();
        let operation = OpReadBack { data };
        Ok(codegen.add_operation(Operation::ReadBack(operation), self.label.clone()))
    }
}
