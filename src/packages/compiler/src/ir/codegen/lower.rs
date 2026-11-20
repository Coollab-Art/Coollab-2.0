//! `Lower` for the IrNodes whose lowering has logic of its own, and for the
//! sources. The others derive it (`#[data_node(op = OpX)]`).

use super::*;
use crate::data_graph::DynOutputNode;
use crate::pin::InputPin as GraphInputPin;
use runtime::Placeholder;
use runtime::operations::FixedRate;
use runtime::operations::wgpu;
use slots::{Bundle, Narrowing, SlotType};
use utils::user_error;

impl Lower for DtnRenderPass {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let pipeline = codegen.lower_pin(&self.pipeline)?;
        let operation = OpRenderPass {
            label: self.label.clone(),
            bindings: codegen.codegen_bindings(pipeline.from, &self.bindings)?,
            pipeline,
            depth_stencil_attachment: codegen.lower_optional_pin(&self.depth_stencil_attachment)?,
            color_attachments: codegen.lower_pins(&self.color_attachments)?,
            vertex_buffers: codegen.lower_pins(&self.vertex_buffers)?,
            index_buffer: codegen.lower_optional_pin(&self.index_buffer)?,
            vertex_start: codegen.lower_optional_pin(&self.vertex_start)?,
            vertex_end: codegen.lower_optional_pin(&self.vertex_end)?,
            instance_start: codegen.lower_optional_pin(&self.instance_start)?,
            instance_end: codegen.lower_optional_pin(&self.instance_end)?,
        };
        Ok(codegen.add_operation(Operation::RenderPass(Box::new(operation))))
    }
}

impl Lower for DtnComputePass {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let pipeline = codegen.lower_pin(&self.pipeline)?;
        let operation = OpComputePass {
            label: self.label.clone(),
            bindings: codegen.codegen_bindings(pipeline.from, &self.bindings)?,
            pipeline,
            workgroup_count_x: codegen.lower_pin(&self.workgroup_count_x)?,
            workgroup_count_y: codegen.lower_optional_pin(&self.workgroup_count_y)?,
            workgroup_count_z: codegen.lower_optional_pin(&self.workgroup_count_z)?,
        };
        Ok(codegen.add_operation(Operation::ComputePass(Box::new(operation))))
    }
}

impl Lower for DtnRenderPipeline {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpRenderPipeline {
            label: self.label.clone(),
            vertex_shader: codegen.lower_pin(&self.vertex_shader)?,
            fragment_shader: codegen.lower_pin(&self.fragment_shader)?,
            primitive: self.primitive,
            color_targets: self.color_targets.clone(),
            depth_stencil: self.depth_stencil_state.clone(),
            bind_group_layouts: codegen.codegen_pipeline_layouts(&self.bind_group_layouts)?,
            vertex_buffer_layouts: self.vertex_buffer_layouts.clone(),
        };
        Ok(codegen.add_operation(Operation::RenderPipeline(operation)))
    }
}

impl Lower for DtnComputePipeline {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpComputePipeline {
            label: self.label.clone(),
            compute_shader: codegen.lower_pin(&self.compute_shader)?,
            bind_group_layouts: codegen.codegen_pipeline_layouts(&self.bind_group_layouts)?,
        };
        Ok(codegen.add_operation(Operation::ComputePipeline(operation)))
    }
}

impl Lower for DtnStateWriteDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        codegen.declare_state(&self.state)?;
        if !codegen.written_states.insert(self.state.id) {
            return Err(internal_error!(
                "the state {:?} is written twice in one graph: a state has one writer",
                self.state.id
            ));
        }
        let operation = OpStateWrite {
            label: None,
            id: self.state.id,
            next: codegen.lower_untyped_pin(&self.next)?,
        };
        Ok(codegen.add_operation(Operation::StateWrite(operation)))
    }
}

impl Lower for DtnStateReadDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        codegen.declare_state(&self.state)?;
        let operation = OpStateRead {
            label: None,
            id: self.state.id,
            steps_ago: codegen.lower_pin(&self.steps_ago)?,
            roles: codegen.forwarded_roles(&self.role_inputs, &[&self.state.initial])?,
        };
        Ok(codegen.add_operation(Operation::StateRead(operation)))
    }
}

impl Lower for DtnUniformBuffer {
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
                if field.value_kind != field.encoding.kind() {
                    return Err(internal_error!(
                        "the uniform field '{}' takes a {:?} it stores as a {:?}, which nothing converted (`convert_uniform_fields`)",
                        field.name,
                        field.value_kind,
                        field.encoding
                    ));
                }
                Ok(Uniform {
                    name: field.name.clone(),
                    offset_in_bytes: field.offset,
                    value: codegen.lower_untyped_pin(pin)?,
                    encoding: field.encoding,
                    narrowing: Narrowing::for_role(field.role.as_ref()),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let operation = OpUniformBuffer {
            label: self.label.clone(),
            size_in_bytes: self.layout.size,
            uniforms,
        };
        Ok(codegen.add_operation(Operation::UniformBuffer(operation)))
    }
}

impl Lower for DtnUninitializedImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpUninitializedImage {
            label: self.label.clone(),
            encoding: self.encoding,
            // What it feeds grants it more (`grant_storage_usage`).
            extra_usage: wgpu::TextureUsages::empty(),
            size: codegen.lower_pin(&self.size)?,
        };
        Ok(codegen.add_operation(Operation::UninitializedImage(operation)))
    }
}

impl Lower for DtnFlatImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpFlatImage {
            label: self.label.clone(),
            value: codegen.lower_untyped_pin(&self.value)?,
            size: codegen.lower_pin(&self.size)?,
            encoding: self.encoding,
        };
        Ok(codegen.add_operation(Operation::FlatImage(operation)))
    }
}

impl Lower for DtnMathExpression {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpMathExpression {
            label: Some(
                self.label
                    .clone()
                    .unwrap_or_else(|| self.expression.clone()),
            ),
            segments: bake_template(&self.expression, &pin_names(&self.named_inputs))?,
            inputs: codegen.lower_pins(&self.named_inputs)?,
        };
        Ok(codegen.add_operation(Operation::MathExpression(operation)))
    }
}

impl Lower for DtnTextTemplate {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpTextTemplate {
            label: Some(self.label.clone().unwrap_or_else(|| self.template.clone())),
            segments: bake_template(&self.template, &pin_names(&self.named_inputs))?,
            inputs: codegen.lower_pins(&self.named_inputs)?,
        };
        Ok(codegen.add_operation(Operation::TextTemplate(operation)))
    }
}

impl Lower for DtnImageSize {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        if !matches!(
            self.image.data_type(),
            DataType::IMAGE | DataType::DEPTH_IMAGE
        ) {
            return Err(internal_error!(
                "ImageSize expects an image or depth texture, got {:?}",
                self.image.data_type()
            ));
        }
        let operation = OpImageSize {
            label: self.label.clone(),
            image: InputPin::new(codegen.resolve_pin(&self.image)?),
        };
        Ok(codegen.add_operation(Operation::ImageSize(operation)))
    }
}

impl Lower for ConvertNode {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let from = self.input.data_type();
        if !is_convertible(&from, &self.to) {
            return Err(internal_error!(
                "no conversion from {from:?} to {:?}",
                self.to
            ));
        }
        let operation = OpConvert {
            label: None,
            input: codegen.lower_untyped_pin(&self.input)?,
            to: self.to.clone(),
        };
        Ok(codegen.add_operation(Operation::Convert(operation)))
    }
}

impl Lower for DtnSwitcher {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let scenes = self
            .scenes()
            .iter()
            .map(|scene| codegen.link_body(scene))
            .collect::<Result<Vec<_>>>()?;
        // The transition takes the two images it blends and how far along it
        // is, so unlike a scene it is a *parameterized* unit. Its current time
        // and duration pins exist only alongside it.
        let transition = match self.transition()? {
            Some(transition) => Some(Transition {
                function: codegen.link_body(transition.body)?,
                current_time: InputPin::new(codegen.resolve_pin(transition.current_time)?),
                duration: codegen.lower_pin(transition.duration)?,
            }),
            None => None,
        };
        let operation = OpSwitcher {
            label: self.label.clone(),
            active_scene: codegen.lower_pin(&self.active_scene)?,
            scenes,
            transition,
            roles: codegen.forwarded_roles(self.role_inputs(), &self.callees())?,
        };
        Ok(codegen.add_operation(Operation::Switcher(operation)))
    }
}

/// One output per column of its Table, then the sample rate: the Table's
/// parts (`SlotType::leaves`).
impl Lower for DtnAudioInput {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpAudioInput {
            label: self.label.clone(),
            channels: self.channels(),
            input_duration: self.input_duration,
            output_sample_count: self.output_sample_count,
        };
        Ok(codegen.add_operation(Operation::AudioInput(operation)))
    }
}

/// Outputs the Table, a Bundle of one column per schema entry (lowered to
/// one operand per column).
impl Lower for DtnParseCsv {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpParseCsv {
            label: self.label.clone(),
            bytes: codegen.lower_pin(&self.bytes)?,
            schema: self.schema().to_vec(),
        };
        Ok(codegen.add_operation(Operation::ParseCsv(operation)))
    }
}

/// Outputs the Table, a Bundle of one column per schema entry (lowered to
/// one operand per column).
impl Lower for DtnReadTable {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpReadTable {
            label: self.label.clone(),
            table: self.table_id(),
            schema: self.schema().to_vec(),
        };
        Ok(codegen.add_operation(Operation::ReadTable(operation)))
    }
}

impl Lower for DtnKeepFirstElements {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpKeepFirstElements {
            label: self.label.clone(),
            buffer: codegen.lower_untyped_pin(&self.buffer)?,
            count: codegen.lower_pin(&self.count)?,
        };
        Ok(codegen.add_operation(Operation::KeepFirstElements(operation)))
    }
}

impl Lower for DtnGatherElements {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpGatherElements {
            label: self.label.clone(),
            buffer: codegen.lower_untyped_pin(&self.buffer)?,
            indices: codegen.lower_pin(&self.indices)?,
        };
        Ok(codegen.add_operation(Operation::GatherElements(operation)))
    }
}

/// Each column of the Table passes the operand of its part, named by its
/// id: any of them may be the key.
impl Lower for DtnSortOrder {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let parts = codegen.resolve_input_parts(&self.table)?;
        let columns = self
            .table_bundle()
            .columns()
            .map(|column| {
                Ok(NamedColumn {
                    id: column.id.to_string(),
                    column: UntypedInputPin {
                        from: column_part(self.table_bundle(), &parts, column)?,
                    },
                })
            })
            .collect::<Result<_>>()?;
        let operation = OpSortOrder {
            label: self.label.clone(),
            columns,
            key: codegen.lower_pin(&self.key)?,
            descending: codegen.lower_pin(&self.descending)?,
        };
        Ok(codegen.add_operation(Operation::SortOrder(operation)))
    }
}

/// Each Table passes the operand of its first column, which counts its
/// rows, and of its element ids when it has them.
impl Lower for DtnPairRows {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let mut tables = Vec::new();
        for (pin, bundle) in self.tables.iter().zip(self.bundles()) {
            let parts = codegen.resolve_input_parts(pin)?;
            let counted = bundle
                .columns()
                .next()
                .with_internal_context(|| format!("the Table '{}' has no column", pin.name))?;
            let element_ids = bundle
                .element_ids()
                .map(|ids| column_part(bundle, &parts, ids))
                .transpose()?;
            tables.push(PairedTable {
                wired_into: pin.name.clone(),
                counted: UntypedInputPin {
                    from: column_part(bundle, &parts, counted)?,
                },
                element_ids: element_ids.map(|from| UntypedInputPin { from }),
            });
        }
        let operation = OpPairRows {
            label: self.label.clone(),
            tables,
        };
        Ok(codegen.add_operation(Operation::PairRows(operation)))
    }
}

/// The operand of the column `column` among `parts`, those of a Table of
/// `bundle`.
fn column_part(bundle: &Bundle, parts: &[Operand], column: &slots::Member) -> Result<Operand> {
    bundle
        .leaf_range(&column.id)
        .and_then(|range| parts.get(range.start))
        .copied()
        .with_internal_context(|| format!("the column `{}` is no part of its Table", column.id))
}

impl Lower for DtnColumnsToImage {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let columns = codegen
            .resolve_input_parts(&self.columns)?
            .into_iter()
            .map(|from| UntypedInputPin { from })
            .collect();
        let operation = OpColumnsToImage {
            label: self.label.clone(),
            columns,
        };
        Ok(codegen.add_operation(Operation::ColumnsToImage(operation)))
    }
}

impl Lower for DtnCall {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let compiled = self
            .callee()
            .compiled()
            .map_err(|error| self.at_node(error))?;
        self.verify_module_matches(&compiled.module)?;
        codegen.warnings.extend(
            compiled
                .warnings
                .iter()
                .map(|warning| self.at_node(warning.clone())),
        );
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
        if let Some(node) = self.placed_by
            && !codegen.placed_calls.insert(node)
        {
            return Err(internal_error!(
                "the node {node:?} placed two calls in one function: their states would be one"
            ));
        }
        let operation = OpCall {
            label: Some(self.label.clone()),
            function: codegen.builder.link(&compiled.module),
            arguments,
            placed_by: self.placed_by,
            fixed_rate: self.lower_fixed_rate(codegen)?,
        };
        Ok(codegen.add_operation(Operation::Call(operation)))
    }
}

impl DtnCall {
    /// At a fixed rate, its rate and the clock its ticks are scheduled on.
    fn lower_fixed_rate(&self, codegen: &mut Codegen<'_>) -> Result<Option<FixedRate>> {
        let Some((rate, current_time, time_jump)) = self.fixed_rate() else {
            return Ok(None);
        };
        Ok(Some(FixedRate {
            rate,
            current_time: codegen.lower_pin(current_time)?,
            time_jump: codegen.lower_pin(time_jump)?,
        }))
    }

    /// `error`, of its callee, as the error of the UiNode that placed the call:
    /// what a UI points at.
    fn at_node(&self, error: Error) -> Error {
        let error = error.context(format!("the node '{}'", self.label));
        match self.placed_by {
            Some(node) => error.attach(node),
            None => error,
        }
    }

    /// `module`'s entry reads each parameter as the argument part at its
    /// index is typed, and returns what the call outputs, part by part: the
    /// signature and the module its callee compiled to agree. A Bundle slot
    /// is one parameter or output per part (`SlotType::leaves`).
    fn verify_module_matches(&self, module: &Module) -> Result<()> {
        let entry = module.entry_function();
        let arguments: Vec<DataType> = self
            .arguments()
            .iter()
            .flat_map(|pin| leaf_data_types(&pin.data_type()))
            .collect();
        for (index, parameter) in &entry.parameters {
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
            .flat_map(|spec| {
                leaf_data_types(&spec.data_type)
                    .into_iter()
                    .map(move |data_type| (spec.name.clone(), data_type))
            })
            .collect();
        if outputs.len() != entry.outputs.len() {
            return Err(internal_error!(
                "the call '{}' has {} output parts, but its function returns {}",
                self.label,
                outputs.len(),
                entry.outputs.len()
            ));
        }
        for ((name, data_type), returned) in outputs.iter().zip(&entry.outputs) {
            // A scene may declare its image more precisely than the runtime
            // types the image it returns (an 8-bit SDR render is returned as
            // an image).
            if !data_type.plugs_into(&returned.data_type) {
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

/// Its callee linked like a call's, then called per row: each argument
/// reading rows passes the operand of its column, the tables they read
/// told apart by their parts, so two arguments wired from one Table read
/// one row of it.
impl Lower for DtnForEachRow {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let at_node = |error: Error| {
            let error = error.context(format!("the node '{}'", self.label));
            match self.placed_by {
                Some(node) => error.attach(node),
                None => error,
            }
        };
        let compiled = self.callee().compiled().map_err(at_node)?;
        self.verify_module_matches(&compiled.module)?;
        if compiled
            .module
            .functions()
            .any(|(_, function)| function.operations.iter().any(Operation::records_gpu_work))
        {
            return Err(at_node(
                user_error!(
                    "applied to every row, it works on the GPU, which is not done per row yet"
                )
                .fix("wire single values into it instead of a table"),
            ));
        }
        codegen
            .warnings
            .extend(compiled.warnings.iter().cloned().map(at_node));
        let mut arguments = Vec::new();
        let mut tables: Vec<(Vec<Operand>, RowTable)> = Vec::new();
        for (pin, (_, read)) in self.arguments().iter().zip(self.argument_reads()) {
            let parts = codegen.resolve_input_parts(pin)?;
            let Some(read) = read else {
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
                    .map(|from| UntypedInputPin { from })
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
                            wired_into: pin.name.clone(),
                            element_ids,
                        },
                    ));
                    tables.len() - 1
                }
            };
            arguments.push(RowArgument::Row { table, column });
        }
        if let Some(node) = self.placed_by
            && !codegen.placed_calls.insert(node)
        {
            return Err(internal_error!(
                "the node {node:?} placed two calls in one function: their states would be one"
            ));
        }
        let operation = OpForEachRow {
            label: Some(self.label.clone()),
            body: codegen.builder.link(&compiled.module),
            arguments,
            tables: tables.into_iter().map(|(_, table)| table).collect(),
            columns: self.columns().to_vec(),
            placed_by: self.placed_by,
        };
        Ok(codegen.add_operation(Operation::ForEachRow(operation)))
    }
}

impl DtnForEachRow {
    /// `module`'s entry reads each parameter as its callee's argument part
    /// at its index is typed, a row's value for one reading rows, and
    /// returns a value of each column's.
    fn verify_module_matches(&self, module: &Module) -> Result<()> {
        let entry = module.entry_function();
        let arguments: Vec<DataType> = self
            .argument_reads()
            .iter()
            .flat_map(|(data_type, _)| leaf_data_types(data_type))
            .collect();
        for (index, parameter) in &entry.parameters {
            if arguments.get(*index) != Some(&parameter.data_type) {
                return Err(internal_error!(
                    "'{}', made per row, reads its parameter {index} as {:?}, but its argument there is {:?}",
                    self.label,
                    parameter.data_type,
                    arguments.get(*index)
                ));
            }
        }
        if entry.outputs.len() != self.columns().len() {
            return Err(internal_error!(
                "'{}', made per row, gathers {} columns, but its function returns {}",
                self.label,
                self.columns().len(),
                entry.outputs.len()
            ));
        }
        Ok(())
    }
}

impl Lower for DtnMatchOption {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let some = codegen.link_body(self.some())?;
        let none = codegen.link_body(self.none())?;
        let operation = OpMatchOption {
            label: self.label.clone(),
            option: codegen.lower_untyped_pin(&self.option)?,
            some,
            none,
            placeholder_while_pending: Placeholder::of_data_type(&self.data_type()),
            roles: codegen.forwarded_roles(&self.role_inputs, &[self.some(), self.none()])?,
        };
        Ok(codegen.add_operation(Operation::MatchOption(operation)))
    }
}

/// Its members' parts, one after the other: nothing runs.
impl Lower for DtnBundle {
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
impl Lower for DtnBundleMember {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let parts = codegen.resolve_input_parts(&self.bundle)?;
        let Some(SlotType::Bundle { bundle, .. }) = self.bundle.data_type().as_slot().cloned()
        else {
            return Err(internal_error!(
                "a Bundle member is read out of a {:?}",
                self.bundle.data_type()
            ));
        };
        let member = self.member();
        let parts = bundle
            .leaf_range(&member.id)
            .and_then(|range| parts.get(range))
            .internal_context("a Bundle member's parts out of its Bundle's")?;
        Ok(match (&member.slot_type, parts) {
            (SlotType::Simple(_), [operand]) => GeneratedNode::Operand(*operand),
            _ => GeneratedNode::Parts(parts.into()),
        })
    }
}

impl Lower for DtnConstantDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(GeneratedNode::Operand(
            codegen.out.add_constant(self.value.clone()),
        ))
    }
}

impl Lower for DtnVariableDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        // Two IrNodes declaring one variable is a compiler bug: a producer
        // fans out to many consumers, so a second read IrNode is never needed.
        // (Across units it is legitimate - each has its own function - so this
        // only checks within one.)
        if codegen.out.variables.iter().any(|(id, _)| *id == self.id) {
            return Err(internal_error!(
                "the variable '{}' is declared twice in one compilation unit - connect the existing node's producer to both consumers instead",
                self.id
            ));
        }
        codegen
            .out
            .variables
            .push((self.id.clone(), (*self.variable).clone()));
        Ok(GeneratedNode::Operand(
            codegen.out.add_variable_read(self.id.clone()),
        ))
    }
}

/// This unit's parameter, which the container supplies per call
/// (`Operand::Parameter`). See `85-IrGraph and OpList.md`.
impl Lower for DtnParameterDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        codegen.lower_parameter(self.index, &self.data_type, self.role.as_ref())
    }
}

fn pin_names<K: PinKind>(pins: &[GraphInputPin<K>]) -> Vec<&str> {
    pins.iter().map(|pin| pin.name.as_str()).collect()
}
