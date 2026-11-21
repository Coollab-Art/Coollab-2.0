//! `Lower` for the IrNodes whose lowering has logic of its own, and for the
//! sources. The others derive it (`#[data_node(op = OpX)]`).

use super::*;
use crate::data_graph::DynOutputNode;
use crate::pin::InputPin as GraphInputPin;
use runtime::Placeholder;
use runtime::operations::wgpu;
use runtime::operations::{CallRate, FixedRate, MinRate};
use slots::{Narrowing, SlotType, Table, TypeKind};
use utils::unsupported_error;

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
            invocation_count_x: codegen.lower_pin(&self.invocation_count_x)?,
            invocation_count_y: codegen.lower_optional_pin(&self.invocation_count_y)?,
            invocation_count_z: codegen.lower_optional_pin(&self.invocation_count_z)?,
            workgroup_size: self.workgroup_size,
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
        let seed_arguments = codegen.declare_state(&self.state, &self.seed_arguments)?;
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
            seed_arguments,
        };
        Ok(codegen.add_operation(Operation::StateWrite(operation)))
    }
}

impl Lower for DtnStateReadDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let seed_arguments = codegen.declare_state(&self.state, &self.seed_arguments)?;
        let operation = OpStateRead {
            label: None,
            id: self.state.id,
            steps_ago: codegen.lower_pin(&self.steps_ago)?,
            seed_arguments,
            roles: codegen.forwarded_roles(&self.role_inputs, &[&self.state.seed])?,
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
        if !self.image.data_type().is_image() {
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
        verify_kind_step(
            &self.input.data_type(),
            &self.to,
            self.conversion.reading.kind.as_ref(),
        )?;
        let operation = OpConvert {
            label: None,
            input: codegen.lower_untyped_pin(&self.input)?,
            to: self.to.clone(),
            conversion: self.conversion,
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
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
            count: codegen.lower_pin(&self.count)?,
        };
        Ok(codegen.add_operation(Operation::KeepFirstElements(operation)))
    }
}

impl Lower for DtnElementCount {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpElementCount {
            label: self.label.clone(),
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
        };
        Ok(codegen.add_operation(Operation::ElementCount(operation)))
    }
}

impl Lower for DtnGatherElements {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpGatherElements {
            label: self.label.clone(),
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
            indices: codegen.lower_pin(&self.indices)?,
        };
        Ok(codegen.add_operation(Operation::GatherElements(operation)))
    }
}

impl Lower for DtnGrowBuffer {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpGrowBuffer {
            label: self.label.clone(),
            buffer: InputPin::new(codegen.lower_untyped_pin(&self.buffer)?.from),
            capacity: codegen.lower_pin(&self.capacity)?,
        };
        Ok(codegen.add_operation(Operation::GrowBuffer(operation)))
    }
}

impl Lower for DtnUninitializedBuffer {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let operation = OpUninitializedBuffer {
            label: self.label.clone(),
            element: self.element,
            like: InputPin::new(codegen.lower_untyped_pin(&self.like)?.from),
        };
        Ok(codegen.add_operation(Operation::UninitializedBuffer(operation)))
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
        let operation = OpPairRows {
            label: self.label.clone(),
            tables,
        };
        Ok(codegen.add_operation(Operation::PairRows(operation)))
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

impl Lower for DtnConvertImage {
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
            label: self.label.clone(),
            image: codegen.lower_pin(&self.image)?,
            target: codegen.lower_pin(&self.target)?,
            also_accepted: self.also_accepted.clone(),
            losses: self.losses,
            reading: self.reading,
            fitted,
        };
        Ok(codegen.add_operation(Operation::ConvertImage(operation)))
    }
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
            label: Some(self.label.clone()),
            function: codegen.builder.link(&compiled.module),
            arguments,
            placed_by: self.placed_by,
            rate: self.rate_pins().lower(codegen)?,
        };
        Ok(codegen.add_operation(Operation::Call(operation)))
    }
}

impl DtnCall {
    /// Its callee compiled, checked against what it is called with, its
    /// warnings added to the unit's - each, like its errors, the UiNode's
    /// that placed the call.
    fn compiled_callee<'a>(&'a self, codegen: &mut Codegen<'_>) -> Result<&'a crate::Compiled> {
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
        Ok(compiled)
    }

    /// Notes the UiNode that placed it, if one did: one placing two calls in
    /// one function would give them one state, a bug.
    fn note_placement(&self, codegen: &mut Codegen<'_>) -> Result<()> {
        if let Some(node) = self.placed_by
            && !codegen.placed_calls.insert(node)
        {
            return Err(internal_error!(
                "the UiNode {node} placed two calls in one function: their states would be one"
            ));
        }
        Ok(())
    }

    /// `error`, of its callee, as the error of the UiNode that placed the call:
    /// what a UI points at.
    fn at_node(&self, error: Error) -> Error {
        self.attach_to_placing_node(error.context(format!("the node '{}'", self.label)))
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
            // An image carries its encoding, so one of a subtype is one of
            // the type declared - but no `Color` is declared `Radiance`,
            // which its caller would show tonemapped.
            let is_optional =
                |data_type: &DataType| data_type.as_slot().is_some_and(SlotType::is_optional);
            let color_kind = |data_type: &DataType| {
                data_type
                    .as_slot()
                    .and_then(SlotType::as_simple)
                    .map(|simple| *simple.kind())
                    .filter(TypeKind::is_color)
            };
            let is_image_of_a_subtype = data_type.is_image()
                && returned.data_type.plugs_into(data_type)
                && is_optional(data_type) == is_optional(&returned.data_type)
                && !matches!(
                    (color_kind(data_type), color_kind(&returned.data_type)),
                    (Some(declared), Some(returned)) if declared != returned
                );
            if !data_type.plugs_into(&returned.data_type) && !is_image_of_a_subtype {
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
impl Lower for DtnForEachRow {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let mut call = self.call.clone();
        call.label = self.label.clone();
        let compiled = call.compiled_callee(codegen)?;
        if compiled
            .module
            .functions()
            .any(|(_, function)| function.operations.iter().any(Operation::records_gpu_work))
        {
            return Err(call.at_node(
                unsupported_error!("a scene working on the GPU applied to every row")
                    .fix("wire single values into it instead of a table"),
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
            label: Some(call.label.clone()),
            body: codegen.builder.link(&compiled.module),
            arguments,
            tables: tables.into_iter().map(|(_, table)| table).collect(),
            columns: self
                .columns()
                .iter()
                .map(|column| column.encoding)
                .collect(),
            placed_by: call.placed_by,
        };
        Ok(codegen.add_operation(Operation::ForEachRow(operation)))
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

impl Lower for DtnStoredReadDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operand
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        // Two IrNodes reading one value is a compiler bug: a producer fans out
        // to many consumers, so a second read IrNode is never needed. (Across
        // units it is legitimate - each has its own function - so this only
        // checks within one.)
        if codegen
            .out
            .stored_reads
            .iter()
            .any(|read| read.key == self.read.key)
        {
            return Err(internal_error!(
                "the value {} is read twice in one compilation unit - connect the existing node's producer to both consumers instead",
                self.read.key
            ));
        }
        Ok(GeneratedNode::Operand(
            codegen.out.add_stored_read((*self.read).clone()),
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
        codegen.lower_parameter(
            self.index,
            &self.data_type,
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

impl Lower for DtnReadBack {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let data = codegen
            .resolve_input_parts(&self.data)?
            .into_iter()
            .map(|from| UntypedInputPin { from })
            .collect();
        let operation = OpReadBack {
            label: self.label.clone(),
            data,
        };
        Ok(codegen.add_operation(Operation::ReadBack(operation)))
    }
}
