//! `Lower` for the nodes whose lowering has logic of its own, and for the
//! sources. The others derive it (`#[data_node(op = OpX)]`).

use super::*;
use crate::data_graph::DynOutputNode;
use crate::pin::InputPin as GraphInputPin;
use runtime::Placeholder;
use runtime::operations::{FixedRate, UpdateRate};
use slots::InheritedRole;
use runtime::operations::wgpu;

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
                Ok(Uniform {
                    offset_in_bytes: field.offset,
                    value: codegen.lower_untyped_pin(pin)?,
                    encoding: field.encoding,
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

impl Lower for DtnPerChannel {
    fn lowers_to(&self) -> LowersTo {
        LowersTo::Operation
    }
    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode> {
        // The body is a function Buffer -> Buffer, called once per channel.
        let body = codegen.link_body(&self.body)?;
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
            roles: codegen.forwarded_roles(&self.role_inputs, &[&self.body])?,
        };
        Ok(codegen.add_operation(Operation::PerChannel(operation)))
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
        let fixed_rate = match self.update_rate() {
            UpdateRate::EveryFrame => None,
            UpdateRate::Fixed {
                period,
                max_ticks_per_frame,
            } => {
                let (current_time, time_jump) = self
                    .rate_clock()
                    .internal_context("a call at a fixed rate has no clock pins")?;
                let roles = || {
                    self.arguments()
                        .iter()
                        .enumerate()
                        .filter_map(|(index, pin)| match &pin.role {
                            Some(Role::Inherited(role)) => Some((index, role)),
                            Some(_) | None => None,
                        })
                };
                Some(FixedRate {
                    period,
                    max_ticks_per_frame,
                    current_time: codegen.lower_pin(current_time)?,
                    time_jump: codegen.lower_pin(time_jump)?,
                    clock_parameters: roles()
                        .filter_map(|(index, role)| match role {
                            InheritedRole::Clock(role) => Some((index, *role)),
                            _ => None,
                        })
                        .collect(),
                    tick_progress_parameters: roles()
                        .filter(|(_, role)| **role == InheritedRole::TickProgress)
                        .map(|(index, _)| index)
                        .collect(),
                })
            }
        };
        let operation = OpCall {
            label: Some(self.label.clone()),
            function: codegen.builder.link(&compiled.module),
            arguments,
            placed_by: self.placed_by,
            fixed_rate,
        };
        Ok(codegen.add_operation(Operation::Call(operation)))
    }
}

impl DtnCall {
    /// `error`, of its callee, as the error of the node that placed the call:
    /// what a UI points at.
    fn at_node(&self, error: Error) -> Error {
        let error = error.context(format!("the node '{}'", self.label));
        match self.placed_by {
            Some(node) => error.attach(node),
            None => error,
        }
    }

    /// `module`'s entry reads each parameter as the argument at its index is
    /// typed, and returns what the call outputs: the signature and the
    /// module its callee compiled to agree.
    fn verify_module_matches(&self, module: &Module) -> Result<()> {
        let entry = module.entry_function();
        for (index, parameter) in &entry.parameters {
            let data_type = &parameter.data_type;
            let argument = self.arguments().get(*index).map(|pin| pin.data_type());
            if argument.as_ref() != Some(data_type) {
                return Err(internal_error!(
                    "the call '{}' reads its parameter {index} as {data_type:?}, but its argument there is {argument:?}",
                    self.label
                ));
            }
        }
        let returned = entry.output.as_ref().map(|output| &output.data_type);
        // A scene may declare its image more precisely than the runtime types
        // the image it returns (an 8-bit SDR render is returned as an image).
        if !returned.is_some_and(|returned| self.data_type().plugs_into(returned)) {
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
        // Two nodes declaring one variable is a compiler bug: a producer
        // fans out to many consumers, so a second read node is never needed.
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
        codegen.parameter(self.index, &self.data_type, self.role.as_ref())
    }
}

fn pin_names<K: PinKind>(pins: &[GraphInputPin<K>]) -> Vec<&str> {
    pins.iter().map(|pin| pin.name.as_str()).collect()
}
