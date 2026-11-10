//! `Lower` for the nodes whose lowering has logic of its own, and for the
//! sources. The others derive it (`#[data_node(op = OpX)]`).

use super::*;
use crate::data_graph::DynOutputNode;
use crate::pin::InputPin as GraphInputPin;
use runtime::Placeholder;
use runtime::operations::wgpu;
use values::prelude::{ColorValue, Value};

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
                Ok(Uniform {
                    offset_in_bytes: field.offset,
                    value: codegen.lower_untyped_pin(pin)?,
                    shader_type: field.shader_type,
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
            format: self.format,
            // What it feeds grants it more (`grant_storage_usage`).
            extra_usage: wgpu::TextureUsages::empty(),
            size: codegen.lower_pin(&self.size)?,
        };
        Ok(codegen.add_operation(Operation::UninitializedImage(operation)))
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
        if !matches!(self.image.data_type(), DataType::Image | DataType::Depth) {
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
        if self.subgraphs.is_empty() {
            return Ok(lower_empty_switcher(self, codegen));
        }
        let scenes = self
            .subgraphs
            .iter()
            .map(|scene| compile_unit(scene.as_ref(), &[], &[DataType::Image], codegen.builder))
            .collect::<Result<Vec<_>>>()?;
        // The transition takes the two images it blends and how far along it
        // is, so unlike a scene it is a *parameterized* unit. Its clock and
        // duration pins exist only alongside it.
        let transition = match self.transition() {
            Some((body, time, duration)) => Some(Transition {
                function: compile_unit(
                    body,
                    &[DataType::Image, DataType::Image, DataType::Float],
                    &[DataType::Image],
                    codegen.builder,
                )?,
                time: codegen.lower_pin(time)?,
                duration: codegen.lower_pin(duration)?,
            }),
            None => None,
        };
        let operation = OpSwitcher {
            label: self.label.clone(),
            active_scene: codegen.lower_pin(&self.active_scene)?,
            reset_time_on_scene_change: codegen.lower_pin(&self.reset_time_on_scene_change)?,
            scenes,
            transition,
        };
        Ok(codegen.add_operation(Operation::Switcher(operation)))
    }
}

/// Nothing to switch between, yet the consumer is owed an image: a
/// transparent one of the render size.
fn lower_empty_switcher(switcher: &DtnSwitcher, codegen: &mut Codegen<'_>) -> GeneratedNode {
    let transparent = Value::Color(ColorValue::TRANSPARENT);
    let color = codegen.out.add_source(Source::Constant(transparent));
    let size = codegen.out.add_source(Source::RenderSize);
    codegen.add_operation(Operation::FlatColorImage(OpFlatColorImage {
        label: switcher.label.clone(),
        color: InputPin::new(OutputPinRef::Source(color)),
        size: InputPin::new(OutputPinRef::Source(size)),
    }))
}

impl Lower for DtnPerChannel {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        // The body is a function Buffer -> Buffer, called once per channel.
        let body = compile_unit(
            self.body.as_ref(),
            &[DataType::Buffer],
            &[DataType::Buffer],
            codegen.builder,
        )?;
        let label = format!(
            "PerChannel({})",
            codegen
                .builder
                .function(body)?
                .output_label()
                .unwrap_or("?")
        );
        let operation = OpPerChannel {
            label: Some(label),
            audio: codegen.lower_pin(&self.audio)?,
            body,
        };
        Ok(codegen.add_operation(Operation::PerChannel(operation)))
    }
}

impl Lower for DtnCall {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        self.verify_module_matches()?;
        let arguments = self
            .arguments()
            .iter()
            .map(|pin| codegen.lower_untyped_pin(pin))
            .collect::<Result<Vec<_>>>()?;
        if let Some(node) = self.placed_by
            && !codegen.placed_calls.insert(node)
        {
            return Err(internal_error!(
                "the node {node:?} placed two calls in one function: their states would be one"
            ));
        }
        let operation = OpCall {
            label: Some(self.label.clone()),
            function: codegen.builder.link(self.module()),
            arguments,
            placed_by: self.placed_by,
        };
        Ok(codegen.add_operation(Operation::Call(operation)))
    }
}

impl DtnCall {
    /// The module's entry reads each parameter as the argument of its slot
    /// is typed, and returns what the call outputs: the signature and the
    /// module it was built from agree.
    fn verify_module_matches(&self) -> Result<()> {
        let entry = self.module().entry_function();
        for source in &entry.sources {
            let Source::GraphInput { slot, data_type } = source else {
                continue;
            };
            let argument = self.arguments().get(*slot).map(|pin| pin.data_type());
            if argument.as_ref() != Some(data_type) {
                return Err(internal_error!(
                    "the call '{}' reads its parameter {slot} as {data_type:?}, but its argument there is {argument:?}",
                    self.label
                ));
            }
        }
        let returned = entry.output.as_ref().map(|output| &output.data_type);
        if returned != Some(&self.data_type()) {
            return Err(internal_error!(
                "the call '{}' outputs {:?}, but its function returns {returned:?}",
                self.label,
                self.data_type()
            ));
        }
        Ok(())
    }
}

impl Lower for DtnMatchOptionDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        let output = [self.data_type()];
        let some = compile_unit(
            self.some(),
            std::slice::from_ref(self.inner()),
            &output,
            codegen.builder,
        )?;
        let none = compile_unit(self.none(), &[], &output, codegen.builder)?;
        let operation = OpMatchOption {
            label: self.label.clone(),
            option: codegen.lower_untyped_pin(&self.option)?,
            some,
            none,
            placeholder_while_pending: Placeholder::of_data_type(&self.data_type()),
        };
        Ok(codegen.add_operation(Operation::MatchOption(operation)))
    }
}

impl Lower for DtnConstantDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Source
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(codegen.add_source(Source::Constant(self.value.clone())))
    }
}

impl Lower for DtnVariableDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Source
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        if let VariableOrigin::Declared(variable) = &self.origin {
            // Two nodes declaring one variable is a compiler bug: a producer
            // fans out to many consumers, so a second read node is never
            // needed. (Across units it is legitimate - each has its own
            // function - so this only checks within one.)
            if codegen.out.variables.iter().any(|(id, _)| *id == self.id) {
                return Err(internal_error!(
                    "the variable '{}' is declared twice in one compilation unit - connect the existing node's producer to both consumers instead",
                    self.id
                ));
            }
            codegen
                .out
                .variables
                .push((self.id.clone(), (**variable).clone()));
        }
        Ok(codegen.add_source(Source::Variable(self.id.clone())))
    }
}

impl Lower for DtnRenderSize {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Source
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(codegen.add_source(Source::RenderSize))
    }
}

impl Lower for DtnCurrentDate {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Source
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(codegen.add_source(Source::Date))
    }
}

/// A graph input is this unit's parameter, which the container supplies per
/// call (`Source::GraphInput`). See `85-IrGraph and OpList.md`.
impl Lower for DtnGraphInputDyn {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Source
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        Ok(codegen.add_source(Source::GraphInput {
            slot: self.slot,
            data_type: self.data_type.clone(),
        }))
    }
}

fn pin_names<K: PinKind>(pins: &[GraphInputPin<K>]) -> Vec<&str> {
    pins.iter().map(|pin| pin.name.as_str()).collect()
}
