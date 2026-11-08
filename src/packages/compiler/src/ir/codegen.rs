//! Generates the `Module` the runtime runs from one unit's `IrGraph`: the
//! unit's flat, executable `Function`, and the functions it calls. Each IR
//! node resolves to an `OutputPinRef` - operations append to the ordered
//! execution list, sources to the resolved-on-reference pool - and a graph
//! input becomes the function's *parameter* (`Source::GraphInput`). A **gated
//! container** (a switcher scene, a frame-history fallback, a `PerChannel`
//! body) holds an unexpanded node and is a separate compilation unit, a
//! function of the module it calls (`compile_unit`). An unplugged pin is a
//! codegen error. See `85-IrGraph and OpList.md` and `222-Flat Module.md`.

use super::*;
use crate::compile::{compile_unit, verify_signature};
#[cfg(test)]
use crate::ir;
// The generated, thin pin - not the compiler's fat `pin::InputPin` (see
// `116-Ir Prefix and Pin Type Naming.md`).
use runtime::operations::input_pin::{InputPin, UntypedInputPin};
use runtime::operations::wgpu;
use std::collections::HashMap;
use utils::OptionExt;
use utils::{Result, internal_error};

/// Lower a self-contained root node (typically a `Graph`, but any node works: a
/// Switcher scene or a FrameHistoryRead fallback is generated the same way)
/// into a module whose entry it is. The node has no parent inputs; its
/// primary output is the entry's output. See `107-Ir Holds a Node.md`.
pub fn codegen(root: &IrGraph) -> Result<Module> {
    let mut builder = ModuleBuilder::new();
    let entry = codegen_function(root, &mut builder)?;
    builder.finish(entry)
}

/// The function of one unit of a module being built, not added yet: the
/// functions it calls are added to `builder`.
pub(crate) fn codegen_function(root: &IrGraph, builder: &mut ModuleBuilder) -> Result<Function> {
    let mut codegen = Codegen {
        out: Function::default(),
        builder,
    };
    let outputs = codegen.flatten_graph(root, &[])?;
    codegen.out.output = outputs.first().copied();
    Ok(codegen.out)
}

struct Codegen<'a> {
    out: Function,
    /// Where the functions this unit calls go.
    builder: &'a mut ModuleBuilder,
}

/// Immutable view of the node list currently being flattened.
struct GraphView<'a> {
    nodes: &'a [IrNode],
    /// `OutputPinRef` feeding each `GraphInput` slot (the parent's producers).
    input_refs: &'a [OutputPinRef],
}

/// How an IR node generated; decides how a requested output index on it is
/// addressed. An operation's outputs live on the one generated op (indexed by
/// `output`); an inlined subgraph's named outputs each map to a *different*
/// inner producer, so grafting an index onto one ref would be wrong.
/// See `125-Multi-Output Operations.md`.
#[derive(Clone)]
enum GeneratedNode {
    Operation(OpIndex),
    /// A single-output producer whose ref is used as-is: a source, or a
    /// `GraphInput` fed by the parent.
    Single(OutputPinRef),
}

/// IR `NodeIndex` -> its generated form, per graph instance.
#[derive(Default)]
struct Memo {
    nodes: HashMap<NodeIndex, GeneratedNode>,
}

impl Codegen<'_> {
    /// Force-resolve every operation node (preserves side-effecting / unreferenced
    /// ones), in node order; sources are added lazily when first referenced.
    fn flatten_nodes(&mut self, view: &GraphView, memo: &mut Memo) -> Result<()> {
        for (i, node) in view.nodes.iter().enumerate() {
            if is_operation(node) {
                self.resolve_node(view, memo, NodeIndex(i))?;
            }
        }
        Ok(())
    }

    /// Flatten a whole graph, returning one resolved producer per named output.
    fn flatten_graph(
        &mut self,
        graph: &IrGraph,
        input_refs: &[OutputPinRef],
    ) -> Result<Vec<OutputPinRef>> {
        if graph.outputs.is_empty() {
            return Err(internal_error!("graph has no output"));
        }
        let view = GraphView {
            nodes: &graph.nodes,
            input_refs,
        };
        let mut memo = Memo::default();
        self.flatten_nodes(&view, &mut memo)?;
        graph
            .outputs
            .iter()
            .map(|output| self.resolve_pin_ref(&view, &mut memo, output.from))
            .collect()
    }

    /// Resolve an IR pin address (node + output index) to its generated producer.
    fn resolve_pin_ref(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        pin: OutputPinAddress,
    ) -> Result<OutputPinRef> {
        match self.resolve_node(view, memo, pin.node)? {
            GeneratedNode::Operation(op) => Ok(OutputPinRef::Operation {
                op,
                output: pin.output,
            }),
            GeneratedNode::Single(reference) => {
                if pin.output != 0 {
                    return Err(internal_error!(
                        "single-output producer addressed at output {}",
                        pin.output
                    ));
                }
                Ok(reference)
            }
        }
    }

    /// Resolve a node (by index) to its generated form: append the generated
    /// operation, or add the source to the pool.
    /// This is where codegen hardcodes what to do with each kind of node, and
    /// where the operation/source distinction is (re)introduced - the IR has
    /// none. See `91-IrNode Unification.md`. Memoized per graph instance.
    fn resolve_node(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        index: NodeIndex,
    ) -> Result<GeneratedNode> {
        if let Some(generated) = memo.nodes.get(&index) {
            return Ok(generated.clone());
        }
        let generated = match &view.nodes[index.0] {
            // --- Operations: appended to the ordered execution list ---
            IrNode::RenderPass(render_pass) => {
                let pipeline =
                    InputPin::new(self.resolve_pin(view, memo, &render_pass.pipeline)?);
                let bind_groups = render_pass
                    .bind_groups
                    .iter()
                    .map(|slot| {
                        Ok((
                            slot.group_index,
                            InputPin::new(self.resolve_pin(view, memo, &slot.bind_group)?),
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                self.verify_render_pass_bind_groups(&pipeline, &bind_groups)?;
                let depth_stencil_attachment =
                    self.resolve_optional_pin(view, memo, &render_pass.depth_stencil_attachment)?;
                let color_attachments = render_pass
                    .color_attachments
                    .iter()
                    .map(|pin| Ok(InputPin::new(self.resolve_pin(view, memo, pin)?)))
                    .collect::<Result<Vec<_>>>()?;
                let vertex_buffers = render_pass
                    .vertex_buffers
                    .iter()
                    .map(|pin| Ok(InputPin::new(self.resolve_pin(view, memo, pin)?)))
                    .collect::<Result<Vec<_>>>()?;
                let index_buffer =
                    self.resolve_optional_pin(view, memo, &render_pass.index_buffer)?;
                let vertex_end = self.resolve_optional_pin(view, memo, &render_pass.vertex_end)?;
                let vertex_start =
                    self.resolve_optional_pin(view, memo, &render_pass.vertex_start)?;
                let instance_end =
                    self.resolve_optional_pin(view, memo, &render_pass.instance_end)?;
                let instance_start =
                    self.resolve_optional_pin(view, memo, &render_pass.instance_start)?;
                op_ref(
                    self.out
                        .add_operation(Operation::RenderPass(Box::new(OpRenderPass {
                            label: render_pass.label.clone(),
                            pipeline,
                            bind_groups,
                            depth_stencil_attachment,
                            color_attachments,
                            vertex_buffers,
                            index_buffer,
                            vertex_start,
                            vertex_end,
                            instance_end,
                            instance_start,
                        }))),
                )
            }
            IrNode::ComputePass(compute_pass) => {
                let pipeline =
                    InputPin::new(self.resolve_pin(view, memo, &compute_pass.pipeline)?);
                let bind_groups = compute_pass
                    .bind_groups
                    .iter()
                    .map(|slot| {
                        Ok((
                            slot.group_index,
                            InputPin::new(self.resolve_pin(view, memo, &slot.bind_group)?),
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let storage_group_layouts = compute_pass
                    .storage_group_layouts
                    .iter()
                    .map(|slot| {
                        Ok((
                            slot.group_index,
                            InputPin::new(self.resolve_pin(view, memo, &slot.layout)?),
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                self.verify_compute_pass_bind_groups(
                    &pipeline,
                    &bind_groups,
                    &storage_group_layouts,
                )?;
                let mut storage_outputs = Vec::with_capacity(compute_pass.storage_outputs.len());
                for slot in &compute_pass.storage_outputs {
                    if !storage_group_layouts
                        .iter()
                        .any(|(group_index, _)| *group_index == slot.output.group_index)
                    {
                        return Err(internal_error!(
                            "the compute pass writes a storage texture at group {}, but declares no storage group layout there",
                            slot.output.group_index
                        ));
                    }
                    storage_outputs.push(StorageOutputDesc {
                        group_index: slot.output.group_index,
                        binding: slot.output.binding,
                        format: slot.output.format,
                        size: InputPin::new(self.resolve_pin(view, memo, &slot.size)?),
                    });
                }
                let workgroup_count_x =
                    InputPin::new(self.resolve_pin(view, memo, &compute_pass.workgroup_count_x)?);
                let workgroup_count_y =
                    self.resolve_optional_pin(view, memo, &compute_pass.workgroup_count_y)?;
                let workgroup_count_z =
                    self.resolve_optional_pin(view, memo, &compute_pass.workgroup_count_z)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ComputePass(Box::new(OpComputePass {
                            label: compute_pass.label.clone(),
                            pipeline,
                            bind_groups,
                            storage_group_layouts,
                            storage_outputs,
                            workgroup_count_x,
                            workgroup_count_y,
                            workgroup_count_z,
                        }))),
                )
            }
            IrNode::FrameHistoryWrite(node) => {
                let image = self.resolve_pin(view, memo, &node.image)?;
                op_ref(
                    self.out
                        .add_operation(Operation::FrameHistoryWrite(OpFrameHistoryWrite {
                            history_id: node.history_id,
                            max_frames_ago: node.max_frames_ago,
                            image: InputPin::new(image),
                        })),
                )
            }
            IrNode::FrameHistoryRead(node) => {
                let frames_ago = self.resolve_pin(view, memo, &node.frames_ago)?;
                // The fallback is a generator (no parent inputs), generated as its own
                // self-contained sequence - like a Switcher scene.
                verify_signature(node.fallback.as_ref(), &[], &[DataType::Image])?;
                let fallback = compile_unit(node.fallback.clone_box(), self.builder)?;
                op_ref(
                    self.out
                        .add_operation(Operation::FrameHistoryRead(OpFrameHistoryRead {
                            history_id: node.history_id,
                            frames_ago: InputPin::new(frames_ago),
                            fallback,
                        })),
                )
            }
            IrNode::ShaderModule(node) => op_ref(self.out.add_operation(Operation::ShaderModule(
                OpShaderModule {
                    label: node.label.clone(),
                    code: node.code.clone(),
                    language: node.language,
                    stage: node.stage,
                    entry_point: node.entry_point.clone(),
                },
            ))),
            IrNode::BindGroupLayout(node) => op_ref(self.out.add_operation(
                Operation::BindGroupLayout(OpBindGroupLayout {
                    label: node.label.clone(),
                    layout: node.layout.clone(),
                }),
            )),
            IrNode::BindGroup(bind_group) => {
                let op = self.codegen_bind_group(view, memo, bind_group)?;
                op_ref(self.out.add_operation(Operation::BindGroup(op)))
            }
            IrNode::Sampler(node) => {
                let magnification =
                    InputPin::new(self.resolve_pin(view, memo, &node.magnification)?);
                let minification =
                    InputPin::new(self.resolve_pin(view, memo, &node.minification)?);
                let mipmap = InputPin::new(self.resolve_pin(view, memo, &node.mipmap_mode)?);
                let address_mode_u = self.resolve_optional_pin(view, memo, &node.address_mode_u)?;
                let address_mode_v = self.resolve_optional_pin(view, memo, &node.address_mode_v)?;
                let address_mode_w = self.resolve_optional_pin(view, memo, &node.address_mode_w)?;
                op_ref(self.out.add_operation(Operation::Sampler(OpSampler {
                    label: node.label.clone(),
                    magnification,
                    minification,
                    mipmap_mode: mipmap,
                    address_mode_u,
                    address_mode_v,
                    address_mode_w,
                    anisotropy: node.anisotropy,
                })))
            }
            IrNode::RenderPipeline(node) => {
                let vertex_shader = self.resolve_pin(view, memo, &node.vertex_shader)?;
                let fragment_shader = self.resolve_pin(view, memo, &node.fragment_shader)?;
                let bind_group_layouts =
                    self.codegen_pipeline_layouts(view, memo, &node.bind_group_layouts)?;
                op_ref(
                    self.out
                        .add_operation(Operation::RenderPipeline(OpRenderPipeline {
                            label: node.label.clone(),
                            vertex_shader: InputPin::new(vertex_shader),
                            fragment_shader: InputPin::new(fragment_shader),
                            primitive: node.primitive,
                            color_targets: node.color_targets.clone(),
                            depth_stencil: node.depth_stencil_state.clone(),
                            bind_group_layouts,
                            vertex_buffer_layouts: node.vertex_buffer_layouts.clone(),
                        })),
                )
            }
            IrNode::ComputePipeline(node) => {
                let compute_shader = self.resolve_pin(view, memo, &node.compute_shader)?;
                let bind_group_layouts =
                    self.codegen_pipeline_layouts(view, memo, &node.bind_group_layouts)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ComputePipeline(OpComputePipeline {
                            label: node.label.clone(),
                            compute_shader: InputPin::new(compute_shader),
                            bind_group_layouts,
                        })),
                )
            }
            IrNode::FlatColorImage(op) => {
                let color = self.resolve_pin(view, memo, &op.color)?;
                let size = self.resolve_pin(view, memo, &op.size)?;
                op_ref(
                    self.out
                        .add_operation(Operation::FlatColorImage(OpFlatColorImage {
                            label: op.label.clone(),
                            color: InputPin::new(color),
                            size: InputPin::new(size),
                        })),
                )
            }
            IrNode::UninitializedDepth(op) => {
                let size = self.resolve_pin(view, memo, &op.size)?;
                op_ref(self.out.add_operation(Operation::UninitializedDepth(
                    OpUninitializedDepth {
                        label: op.label.clone(),
                        format: op.format,
                        size: InputPin::new(size),
                    },
                )))
            }
            IrNode::UninitializedImage(op) => {
                let size = self.resolve_pin(view, memo, &op.size)?;
                op_ref(self.out.add_operation(Operation::UninitializedImage(
                    OpUninitializedImage {
                        label: op.label.clone(),
                        format: op.format,
                        size: InputPin::new(size),
                    },
                )))
            }
            IrNode::ColorAttachment(op) => {
                let image = self.resolve_pin(view, memo, &op.image)?;
                let clear_color = self.resolve_optional_pin(view, memo, &op.clear_color)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ColorAttachment(OpColorAttachment {
                            label: op.label.clone(),
                            image: InputPin::new(image),
                            clear_color,
                        })),
                )
            }
            IrNode::DepthStencilAttachment(op) => {
                let depth = self.resolve_pin(view, memo, &op.depth)?;
                let clear_depth = self.resolve_optional_pin(view, memo, &op.clear_depth)?;
                op_ref(self.out.add_operation(Operation::DepthStencilAttachment(
                    OpDepthStencilAttachment {
                        label: op.label.clone(),
                        depth: InputPin::new(depth),
                        clear_depth,
                    },
                )))
            }
            IrNode::LoadFile(op) => {
                let path = self.resolve_pin(view, memo, &op.path)?;
                op_ref(self.out.add_operation(Operation::LoadFile(OpLoadFile {
                    label: op.label.clone(),
                    path: InputPin::new(path),
                    is_hot_reloaded: op.is_hot_reloaded,
                    content_hash: op.content_hash,
                })))
            }
            IrNode::EmbeddedFile(op) => op_ref(self.out.add_operation(Operation::EmbeddedFile(
                OpEmbeddedFile {
                    label: op.label.clone(),
                    data: op.data.clone(),
                },
            ))),
            IrNode::DecodeImage(op) => {
                let data = self.resolve_pin(view, memo, &op.data)?;
                op_ref(
                    self.out
                        .add_operation(Operation::DecodeImage(OpDecodeImage {
                            label: op.label.clone(),
                            data: InputPin::new(data),
                        })),
                )
            }
            IrNode::VertexBuffer(op) => op_ref(self.out.add_operation(Operation::VertexBuffer(
                OpVertexBuffer {
                    label: op.label.clone(),
                    data: op.data.clone(),
                    element_count: op.element_count,
                },
            ))),
            IrNode::IndexBuffer(op) => op_ref(self.out.add_operation(Operation::IndexBuffer(
                OpIndexBuffer {
                    label: op.label.clone(),
                    data: op.data.clone(),
                },
            ))),
            IrNode::UniformBuffer(op) => {
                // Each value pin fills the shader-block field of the same name.
                if op.uniforms.len() != op.layout.fields.len() {
                    return Err(internal_error!(
                        "uniform buffer supplies {} values but its shader block has {} fields",
                        op.uniforms.len(),
                        op.layout.fields.len()
                    ));
                }
                let mut uniforms = Vec::with_capacity(op.uniforms.len());
                for pin in &op.uniforms {
                    let field = op
                        .layout
                        .fields
                        .iter()
                        .find(|field| field.name == pin.name)
                        .with_context(|| {
                            format!(
                                "uniform buffer value '{}' matches no field of the shader block",
                                pin.name
                            )
                        })?;
                    let from = self.resolve_pin(view, memo, pin)?;
                    uniforms.push(Uniform {
                        offset: field.offset,
                        value: UntypedInputPin { from },
                        shader_type: field.shader_type,
                    });
                }
                op_ref(
                    self.out
                        .add_operation(Operation::UniformBuffer(OpUniformBuffer {
                            label: op.label.clone(),
                            size: op.layout.size,
                            uniforms,
                        })),
                )
            }
            IrNode::MathExpression(op) => {
                let named_inputs = op
                    .named_inputs
                    .iter()
                    .map(|pin| {
                        Ok(MathExpressionInput {
                            name_in_expression: pin.name.clone(),
                            pin: InputPin::new(self.resolve_pin(view, memo, pin)?),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                op_ref(
                    self.out
                        .add_operation(Operation::MathExpression(OpMathExpression {
                            label: op.label.clone(),
                            expression: op.expression.clone(),
                            named_inputs,
                        })),
                )
            }
            IrNode::FloatToText(op) => {
                let float = self.resolve_pin(view, memo, &op.float)?;
                op_ref(
                    self.out
                        .add_operation(Operation::FloatToText(OpFloatToText {
                            label: op.label.clone(),
                            format: op.format,
                            float: InputPin::new(float),
                        })),
                )
            }
            IrNode::TextTemplate(op) => {
                let named_inputs = op
                    .named_inputs
                    .iter()
                    .map(|pin| {
                        Ok(TextTemplateInput {
                            name_in_template: pin.name.clone(),
                            pin: InputPin::new(self.resolve_pin(view, memo, pin)?),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                op_ref(
                    self.out
                        .add_operation(Operation::TextTemplate(OpTextTemplate {
                            label: op.label.clone(),
                            template: op.template.clone(),
                            named_inputs,
                        })),
                )
            }
            IrNode::ParseFont(op) => {
                let data = self.resolve_pin(view, memo, &op.data)?;
                op_ref(self.out.add_operation(Operation::ParseFont(OpParseFont {
                    label: op.label.clone(),
                    data: InputPin::new(data),
                })))
            }
            IrNode::ParseString(op) => {
                let data = self.resolve_pin(view, memo, &op.data)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ParseString(OpParseString {
                            label: op.label.clone(),
                            data: InputPin::new(data),
                        })),
                )
            }
            IrNode::PlainTextToRichText(op) => {
                let text = self.resolve_pin(view, memo, &op.text)?;
                let style = self.resolve_rich_text_style(
                    view,
                    memo,
                    &op.font_size,
                    &op.font_unit,
                    &op.color,
                )?;
                op_ref(self.out.add_operation(Operation::PlainTextToRichText(
                    OpPlainTextToRichText {
                        label: op.label.clone(),
                        text: InputPin::new(text),
                        style,
                    },
                )))
            }
            IrNode::MarkdownToRichText(op) => {
                let text = self.resolve_pin(view, memo, &op.text)?;
                let style = self.resolve_rich_text_style(
                    view,
                    memo,
                    &op.font_size,
                    &op.font_unit,
                    &op.color,
                )?;
                op_ref(self.out.add_operation(Operation::MarkdownToRichText(
                    OpMarkdownToRichText {
                        label: op.label.clone(),
                        text: InputPin::new(text),
                        style,
                    },
                )))
            }
            IrNode::AnimateTextFall(op) => {
                let text = self.resolve_pin(view, memo, &op.text)?;
                let time = self.resolve_pin(view, memo, &op.time)?;
                let duration = self.resolve_pin(view, memo, &op.duration)?;
                let delay_per_char = self.resolve_pin(view, memo, &op.delay_per_char)?;
                let fall_distance = self.resolve_pin(view, memo, &op.fall_distance)?;
                op_ref(
                    self.out
                        .add_operation(Operation::AnimateTextFall(OpAnimateTextFall {
                            label: op.label.clone(),
                            text: InputPin::new(text),
                            time: InputPin::new(time),
                            duration: InputPin::new(duration),
                            delay_per_char: InputPin::new(delay_per_char),
                            fall_distance: InputPin::new(fall_distance),
                        })),
                )
            }
            IrNode::AnimateTextRotate(op) => {
                let text = self.resolve_pin(view, memo, &op.text)?;
                let time = self.resolve_pin(view, memo, &op.time)?;
                let duration = self.resolve_pin(view, memo, &op.duration)?;
                let delay_per_char = self.resolve_pin(view, memo, &op.delay_per_char)?;
                let rotation_distance = self.resolve_pin(view, memo, &op.rotation_distance)?;
                op_ref(
                    self.out
                        .add_operation(Operation::AnimateTextRotate(OpAnimateTextRotate {
                            label: op.label.clone(),
                            text: InputPin::new(text),
                            time: InputPin::new(time),
                            duration: InputPin::new(duration),
                            delay_per_char: InputPin::new(delay_per_char),
                            rotation_distance: InputPin::new(rotation_distance),
                        })),
                )
            }
            IrNode::AnimateTextScale(op) => {
                let text = self.resolve_pin(view, memo, &op.text)?;
                let time = self.resolve_pin(view, memo, &op.time)?;
                let duration = self.resolve_pin(view, memo, &op.duration)?;
                let delay_per_char = self.resolve_pin(view, memo, &op.delay_per_char)?;
                let start_scale = self.resolve_pin(view, memo, &op.start_scale)?;
                let end_scale = self.resolve_pin(view, memo, &op.end_scale)?;
                op_ref(
                    self.out
                        .add_operation(Operation::AnimateTextScale(OpAnimateTextScale {
                            label: op.label.clone(),
                            text: InputPin::new(text),
                            time: InputPin::new(time),
                            duration: InputPin::new(duration),
                            delay_per_char: InputPin::new(delay_per_char),
                            start_scale: InputPin::new(start_scale),
                            end_scale: InputPin::new(end_scale),
                        })),
                )
            }
            IrNode::ShapeText(op) => {
                let font_system = self.resolve_pin(view, memo, &op.font_system)?;
                let text = self.resolve_pin(view, memo, &op.text)?;
                let line_height_multiplier =
                    self.resolve_pin(view, memo, &op.line_height_multiplier)?;
                let letter_spacing = self.resolve_pin(view, memo, &op.letter_spacing)?;
                let letter_spacing_unit = self.resolve_pin(view, memo, &op.letter_spacing_unit)?;
                let alignment = self.resolve_pin(view, memo, &op.alignment)?;
                let max_width = self.resolve_pin(view, memo, &op.max_width)?;
                let max_width_unit = self.resolve_pin(view, memo, &op.max_width_unit)?;
                let render_size = self.resolve_pin(view, memo, &op.render_size)?;
                op_ref(self.out.add_operation(Operation::ShapeText(OpShapeText {
                    label: op.label.clone(),
                    font_system: InputPin::new(font_system),
                    text: InputPin::new(text),
                    line_height_multiplier: InputPin::new(line_height_multiplier),
                    letter_spacing: InputPin::new(letter_spacing),
                    letter_spacing_unit: InputPin::new(letter_spacing_unit),
                    alignment: InputPin::new(alignment),
                    max_width: InputPin::new(max_width),
                    max_width_unit: InputPin::new(max_width_unit),
                    render_size: InputPin::new(render_size),
                })))
            }
            IrNode::GenerateGlyphAtlas(op) => {
                let font_system = self.resolve_pin(view, memo, &op.font_system)?;
                let layout = self.resolve_pin(view, memo, &op.layout)?;
                op_ref(self.out.add_operation(Operation::GenerateGlyphAtlas(
                    OpGenerateGlyphAtlas {
                        label: op.label.clone(),
                        font_system: InputPin::new(font_system),
                        layout: InputPin::new(layout),
                    },
                )))
            }
            IrNode::TextMesher(op) => {
                let layout = self.resolve_pin(view, memo, &op.layout)?;
                let glyph_info = self.resolve_pin(view, memo, &op.glyph_info)?;
                let render_size = self.resolve_pin(view, memo, &op.render_size)?;
                op_ref(self.out.add_operation(Operation::TextMesher(OpTextMesher {
                    label: op.label.clone(),
                    layout: InputPin::new(layout),
                    glyph_info: InputPin::new(glyph_info),
                    render_size: InputPin::new(render_size),
                })))
            }
            IrNode::ResizeImage(op) => {
                let image = self.resolve_pin(view, memo, &op.image)?;
                let placement = self.resolve_pin(view, memo, &op.placement)?;
                let filter = self.resolve_pin(view, memo, &op.filter)?;
                let target_size = self.resolve_pin(view, memo, &op.target_size)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ResizeImage(OpResizeImage {
                            label: op.label.clone(),
                            image: InputPin::new(image),
                            target_size: InputPin::new(target_size),
                            behaviour: ResizeBehaviourPins {
                                placement: InputPin::new(placement),
                                filter: InputPin::new(filter),
                            },
                        })),
                )
            }
            IrNode::ImageSize(op) => {
                if !matches!(op.image.data_type(), DataType::Image | DataType::Depth) {
                    return Err(internal_error!(
                        "ImageSize expects an image or depth texture, got {:?}",
                        op.image.data_type()
                    ));
                }
                let image = self.resolve_pin(view, memo, &op.image)?;
                op_ref(self.out.add_operation(Operation::ImageSize(OpImageSize {
                    label: op.label.clone(),
                    image: InputPin::new(image),
                })))
            }
            IrNode::ImageSizeComponent(op) => {
                let size = self.resolve_pin(view, memo, &op.size)?;
                op_ref(self.out.add_operation(Operation::ImageSizeComponent(
                    OpImageSizeComponent {
                        label: op.label.clone(),
                        component: op.component,
                        size: InputPin::new(size),
                    },
                )))
            }
            IrNode::ImageSizeFromComponents(op) => {
                let width = self.resolve_pin(view, memo, &op.width)?;
                let height = self.resolve_pin(view, memo, &op.height)?;
                op_ref(self.out.add_operation(Operation::ImageSizeFromComponents(
                    OpImageSizeFromComponents {
                        label: op.label.clone(),
                        width: InputPin::new(width),
                        height: InputPin::new(height),
                    },
                )))
            }
            IrNode::MultiChannelBufferToImage(op) => {
                let buffer = self.resolve_pin(view, memo, &op.buffer)?;
                op_ref(self.out.add_operation(Operation::MultiChannelBufferToImage(
                    OpMultiChannelBufferToImage {
                        label: op.label.clone(),
                        buffer: InputPin::new(buffer),
                    },
                )))
            }
            IrNode::Convert(op) => {
                let from = op.input.data_type();
                if !is_convertible(from, op.to) {
                    return Err(internal_error!(
                        "no conversion from {from:?} to {:?}",
                        op.to
                    ));
                }
                let input = self.resolve_pin(view, memo, &op.input)?; // ConvertNode keeps a bare erased pin
                op_ref(self.out.add_operation(Operation::Convert(OpConvert {
                    label: None,
                    input: UntypedInputPin { from: input },
                    to: op.to,
                })))
            }
            IrNode::Switcher(switcher) => {
                // Scenes are generators (no parent inputs); each is its own sequence.
                let scenes = switcher
                    .subgraphs
                    .iter()
                    .map(|scene| {
                        verify_signature(scene.as_ref(), &[], &[DataType::Image])?;
                        compile_unit(scene.clone_box(), self.builder)
                    })
                    .collect::<Result<Vec<_>>>()?;
                // The transition takes the two images it blends and how far
                // along it is, so unlike a scene it is a *parameterized* unit.
                // Its clock and duration pins exist only alongside it.
                let transition = match switcher.transition() {
                    Some((body, time, duration)) => {
                        verify_signature(
                            body,
                            &[DataType::Image, DataType::Image, DataType::Float],
                            &[DataType::Image],
                        )?;
                        Some(Transition {
                            function: compile_unit(body.clone_box(), self.builder)?,
                            time: InputPin::new(self.resolve_pin(view, memo, time)?),
                            duration: InputPin::new(self.resolve_pin(view, memo, duration)?),
                        })
                    }
                    None => None,
                };
                let active_scene = self.resolve_pin(view, memo, &switcher.active_scene)?;
                let reset_time_on_scene_change =
                    self.resolve_pin(view, memo, &switcher.reset_time_on_scene_change)?;
                op_ref(self.out.add_operation(Operation::Switcher(OpSwitcher {
                    label: switcher.label.clone(),
                    active_scene: InputPin::new(active_scene),
                    reset_time_on_scene_change: InputPin::new(reset_time_on_scene_change),
                    scenes,
                    transition,
                })))
            }
            IrNode::AudioInput(op) => {
                op_ref(self.out.add_operation(Operation::AudioInput(OpAudioInput {
                    label: op.label.clone(),
                    input_duration: op.input_duration,
                    output_sample_count: op.output_sample_count,
                })))
            }
            IrNode::ConvertTimeToFloat(op) => {
                let time = self.resolve_pin(view, memo, &op.time)?;
                op_ref(self.out.add_operation(Operation::ConvertTimeToFloat(
                    OpConvertTimeToFloat {
                        label: op.label.clone(),
                        input: InputPin::new(time),
                        component: op.component,
                        unit: op.unit,
                    },
                )))
            }
            IrNode::ConvertFloatToInt(op) => {
                let float = self.resolve_pin(view, memo, &op.float)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ConvertFloatToInt(OpConvertFloatToInt {
                            label: op.label.clone(),
                            rounding: op.rounding,
                            float: InputPin::new(float),
                        })),
                )
            }
            IrNode::OrbitCamera(op) => {
                let orbit = self.resolve_pin(view, memo, &op.orbit)?;
                let target = self.resolve_pin(view, memo, &op.target)?;
                let render_size = self.resolve_pin(view, memo, &op.render_size)?;
                op_ref(
                    self.out
                        .add_operation(Operation::OrbitCamera(OpOrbitCamera {
                            label: op.label.clone(),
                            orbit: InputPin::new(orbit),
                            target: InputPin::new(target),
                            render_size: InputPin::new(render_size),
                        })),
                )
            }
            IrNode::Fft(op) => {
                let audio = self.resolve_pin(view, memo, &op.audio)?;
                op_ref(self.out.add_operation(Operation::Fft(OpFft {
                    label: op.label.clone(),
                    audio: InputPin::new(audio),
                    output_sample_count: op.output_sample_count,
                })))
            }
            IrNode::AudioVolume(op) => {
                let audio = self.resolve_pin(view, memo, &op.audio)?;
                op_ref(
                    self.out
                        .add_operation(Operation::AudioVolume(OpAudioVolume {
                            label: op.label.clone(),
                            audio: InputPin::new(audio),
                        })),
                )
            }
            IrNode::PerChannel(op) => {
                let audio = self.resolve_pin(view, memo, &op.audio)?;
                // The first real user of `Function` parameters: the body is
                // a function Buffer -> Buffer, called once per channel with a
                // different argument.
                verify_signature(op.body.as_ref(), &[DataType::Buffer], &[DataType::Buffer])?;
                let body = compile_unit(op.body.clone_box(), self.builder)?;
                let label = format!(
                    "PerChannel({})",
                    self.builder.function(body)?.output_label().unwrap_or("?")
                );
                op_ref(self.out.add_operation(Operation::PerChannel(OpPerChannel {
                    label: Some(label),
                    audio: InputPin::new(audio),
                    body,
                })))
            }
            IrNode::Call(call) => {
                let mut arguments = Vec::with_capacity(call.arguments().len());
                for pin in call.arguments() {
                    arguments.push(UntypedInputPin {
                        from: self.resolve_pin(view, memo, pin)?,
                    });
                }
                let function = self.builder.link(call.module());
                op_ref(self.out.add_operation(Operation::Call(OpCall {
                    label: Some(call.label.clone()),
                    function,
                    arguments,
                })))
            }
            IrNode::VideoPlayer(op) => {
                let time = self.resolve_pin(view, memo, &op.time)?;
                op_ref(
                    self.out
                        .add_operation(Operation::VideoPlayer(OpVideoPlayer {
                            label: op.label.clone(),
                            path: op.path.clone(),
                            time: InputPin::new(time),
                        })),
                )
            }
            // --- Sources: added to the resolved-on-reference pool ---
            IrNode::Constant(source) => GeneratedNode::Single(OutputPinRef::Source(
                self.out.add_source(Source::Constant(source.value.clone())),
            )),
            IrNode::Variable(source) => {
                if let VariableOrigin::Declared(variable) = &source.origin {
                    // Two nodes declaring one variable is a compiler bug: a
                    // producer fans out to many consumers, so a second read node
                    // is never needed. (Across units it is legitimate - each has
                    // its own function - so this only checks within one.)
                    if self.out.variables.iter().any(|(id, _)| *id == source.id) {
                        return Err(internal_error!(
                            "the variable '{}' is declared twice in one compilation unit - connect the existing node's producer to both consumers instead",
                            source.id
                        ));
                    }
                    self.out
                        .variables
                        .push((source.id.clone(), (**variable).clone()));
                }
                GeneratedNode::Single(OutputPinRef::Source(
                    self.out.add_source(Source::Variable(source.id.clone())),
                ))
            }
            IrNode::RenderSize(_) => GeneratedNode::Single(OutputPinRef::Source(
                self.out.add_source(Source::RenderSize),
            )),
            IrNode::CurrentDate(_) => {
                GeneratedNode::Single(OutputPinRef::Source(self.out.add_source(Source::Date)))
            }
            // A graph input is this unit's *parameter*. Inside a graph being
            // spliced into a parent it resolves to the producer the parent
            // wired; at the top of its own compilation unit (a switcher scene,
            // a `PerChannel` body) nobody has - it stays a parameter the
            // container supplies per call, which is what `Source::GraphInput`
            // is. See `85-IrGraph and OpList.md`.
            IrNode::GraphInput(source) => {
                GeneratedNode::Single(match view.input_refs.get(source.slot) {
                    Some(supplied) => *supplied,
                    None => OutputPinRef::Source(self.out.add_source(Source::GraphInput {
                        slot: source.slot,
                        data_type: source.data_type,
                    })),
                })
            }
        };
        memo.nodes.insert(index, generated.clone());
        Ok(generated)
    }

    /// Resolve a single input pin to its generated producer reference, erroring if
    /// the pin is left unplugged.
    fn resolve_pin(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        pin: &dyn InputPinView,
    ) -> Result<OutputPinRef> {
        let from = pin
            .from()
            .with_context(|| format!("input pin '{}' is unplugged", pin.name()))?;
        self.resolve_pin_ref(view, memo, from)
    }

    /// Resolve the styling pins shared by the text-to-rich-text conversion nodes
    /// into the runtime's `RichTextStyle`.
    fn resolve_rich_text_style(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        font_size: &dyn InputPinView,
        font_unit: &dyn InputPinView,
        color: &dyn InputPinView,
    ) -> Result<RichTextStyle> {
        let font_size = self.resolve_pin(view, memo, font_size)?;
        let font_unit = self.resolve_pin(view, memo, font_unit)?;
        let color = self.resolve_pin(view, memo, color)?;
        Ok(RichTextStyle {
            font_size: InputPin::new(font_size),
            font_unit: InputPin::new(font_unit),
            color: InputPin::new(color),
        })
    }

    /// Resolve an optional input pin to its generated pin: absent stays `None`,
    /// present codegens like `resolve_pin`.
    fn resolve_optional_pin<P: InputPinView, T>(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        pin: &Option<P>,
    ) -> Result<Option<InputPin<T>>> {
        Ok(match pin {
            Some(pin) => Some(InputPin::new(self.resolve_pin(view, memo, pin)?)),
            None => None,
        })
    }

    /// A binding with no entry, an entry at a binding the layout doesn't
    /// declare (or at one twice), or a resource kind mismatching the declared
    /// binding type all fail here instead of as an uncaptured wgpu device error
    /// at render time. See `115-Bind Groups and Layouts as IR Nodes.md`,
    /// `114-Positional Runtime Bind Groups.md` and
    /// `149-Bind Group Slots on Pins.md`.
    fn codegen_bind_group(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        bind_group: &DtnBindGroup,
    ) -> Result<OpBindGroup> {
        // Resolve every entry pin up front: the layout op lookup below borrows
        // `self.out`, which `resolve_pin` mutates.
        let mut resolved = Vec::with_capacity(bind_group.entries.len());
        for entry in &bind_group.entries {
            resolved.push((
                entry.binding,
                entry.pin.data_type(),
                self.resolve_pin(view, memo, &entry.pin)?,
            ));
        }
        let layout = InputPin::new(self.resolve_pin(view, memo, &bind_group.layout)?);
        let OutputPinRef::Operation { op, .. } = layout.from else {
            return Err(internal_error!(
                "a bind group's 'layout' pin must be fed by a BindGroupLayout"
            ));
        };
        let Operation::BindGroupLayout(layout_op) = &self.out.operations[op.0] else {
            return Err(internal_error!(
                "a bind group's 'layout' pin must be fed by a BindGroupLayout"
            ));
        };
        let layout_entries = layout_op.layout.entries.clone();
        // The entry list follows the layout's declared interface, so wiring
        // order can't drift.
        let mut entries = Vec::with_capacity(layout_entries.len());
        for layout_entry in &layout_entries {
            let Some((_, data_type, from)) = resolved
                .iter()
                .find(|(binding, ..)| *binding == layout_entry.binding)
            else {
                return Err(internal_error!(
                    "the layout declares binding {} but the bind group has no entry for it",
                    layout_entry.binding
                ));
            };
            // The entry pin carries its producer's data type (see
            // `117-Typed Producers.md`), so the resource kind is derived from
            // it and checked against the layout's declared binding type here.
            let resource = match (&layout_entry.ty, data_type) {
                (wgpu::BindingType::Buffer { .. }, DataType::UniformBuffer) => {
                    BindingResourceDesc::UniformBuffer(InputPin::new(*from))
                }
                (
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        ..
                    },
                    DataType::Depth,
                ) => BindingResourceDesc::DepthTexture(InputPin::new(*from)),
                // Any non-depth texture binding takes a color `Image` producer;
                // the guard keeps a color image out of a depth binding (and the
                // arm above keeps depth out of a color binding). See
                // `127-Depth Texture Type.md`.
                (wgpu::BindingType::Texture { sample_type, .. }, DataType::Image)
                    if *sample_type != wgpu::TextureSampleType::Depth =>
                {
                    BindingResourceDesc::Texture(InputPin::new(*from))
                }
                (wgpu::BindingType::Sampler(_), DataType::Sampler) => {
                    BindingResourceDesc::Sampler(InputPin::new(*from))
                }
                (ty, data_type) => {
                    return Err(internal_error!(
                        "kind mismatch at binding {}: the layout wants {ty:?}, got a {data_type:?} producer",
                        layout_entry.binding
                    ));
                }
            };
            entries.push(BindGroupEntryDesc {
                binding: layout_entry.binding,
                resource,
            });
        }
        if resolved.len() != entries.len() {
            // Entries at bindings the layout doesn't declare, or two entries at
            // one binding (each declared binding matched at most once above).
            let mut bindings: Vec<u32> = resolved.iter().map(|(binding, ..)| *binding).collect();
            bindings.sort_unstable();
            let mut offenders: Vec<u32> = bindings
                .iter()
                .enumerate()
                .filter(|&(index, binding)| {
                    let undeclared = !layout_entries
                        .iter()
                        .any(|layout_entry| layout_entry.binding == *binding);
                    let duplicate = index > 0 && bindings[index - 1] == *binding;
                    undeclared || duplicate
                })
                .map(|(_, binding)| *binding)
                .collect();
            offenders.dedup();
            return Err(internal_error!(
                "the bind group has entries at bindings the layout does not declare (or two entries at one binding): {}",
                offenders
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Ok(OpBindGroup {
            label: bind_group.label.clone(),
            layout,
            entries,
        })
    }

    /// A pipeline op's layout array is positional (index = `@group(N)`, a wgpu
    /// requirement; `None` is an empty group), rebuilt here from the node's
    /// order-independent slot pairs. Shared by both pipeline kinds.
    /// See `130-Node Construction API.md`.
    fn codegen_pipeline_layouts(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        slots: &[BindGroupLayoutSlot],
    ) -> Result<Vec<Option<InputPin<DtyBindGroupLayout>>>> {
        let mut layouts = Vec::new();
        for slot in slots {
            let index = slot.group_index as usize;
            if index >= layouts.len() {
                layouts.resize(index + 1, None);
            }
            if layouts[index].is_some() {
                return Err(internal_error!(
                    "the pipeline links two bind group layouts at group {}",
                    slot.group_index
                ));
            }
            layouts[index] = Some(InputPin::new(self.resolve_pin(view, memo, &slot.layout)?));
        }
        Ok(layouts)
    }

    /// The compute twin of `verify_render_pass_bind_groups`, with one extra rule:
    /// a `Some` pipeline slot is covered by *either* a pre-built bind group *or*
    /// a storage-group layout the pass builds its own group from - exactly one of
    /// the two, never both.
    fn verify_compute_pass_bind_groups(
        &self,
        pipeline: &InputPin<DtyComputePipeline>,
        bind_groups: &[(u32, InputPin<DtyBindGroup>)],
        storage_group_layouts: &[(u32, InputPin<DtyBindGroupLayout>)],
    ) -> Result<()> {
        let OutputPinRef::Operation { op, .. } = pipeline.from else {
            return Err(internal_error!(
                "a compute pass's 'pipeline' pin must be fed by a ComputePipeline"
            ));
        };
        let Operation::ComputePipeline(pipeline_op) = &self.out.operations[op.0] else {
            return Err(internal_error!(
                "a compute pass's 'pipeline' pin must be fed by a ComputePipeline"
            ));
        };
        let mut covered = vec![false; pipeline_op.bind_group_layouts.len()];
        let mut cover = |group_index: u32, layout_from: OutputPinRef| -> Result<()> {
            let slot = group_index as usize;
            let Some(Some(layout)) = pipeline_op.bind_group_layouts.get(slot) else {
                return Err(internal_error!(
                    "the compute pass binds group {group_index}, but its pipeline links no layout there (out of range or an empty group)"
                ));
            };
            if covered[slot] {
                return Err(internal_error!(
                    "the compute pass binds group {group_index} twice"
                ));
            }
            covered[slot] = true;
            if layout_from != layout.from {
                return Err(internal_error!(
                    "the compute pass's group {group_index} was built on a different layout than the one its pipeline links there - the group index is wrong, or the two don't share their layout node"
                ));
            }
            Ok(())
        };
        for (group_index, bind_group_pin) in bind_groups {
            let OutputPinRef::Operation { op, .. } = bind_group_pin.from else {
                return Err(internal_error!(
                    "a compute pass's bind-group pins must be fed by BindGroups"
                ));
            };
            let Operation::BindGroup(bind_group_op) = &self.out.operations[op.0] else {
                return Err(internal_error!(
                    "a compute pass's bind-group pins must be fed by BindGroups"
                ));
            };
            cover(*group_index, bind_group_op.layout.from)?;
        }
        for (group_index, layout_pin) in storage_group_layouts {
            cover(*group_index, layout_pin.from)?;
        }
        for (slot, layout) in pipeline_op.bind_group_layouts.iter().enumerate() {
            if layout.is_some() && !covered[slot] {
                return Err(internal_error!(
                    "the pipeline links a bind group layout at group {slot} but the compute pass binds nothing there"
                ));
            }
        }
        Ok(())
    }

    /// A render pass's bind groups each carry the `@group(N)` they are set at,
    /// but nothing in the runtime checks the bind group was built *for* that
    /// group; error unless group N's bind group sits on the *same* layout op
    /// the pipeline links at slot N (the identity-sharing contract) - otherwise
    /// a mis-indexed list is a late captured device error, or a silent wrong
    /// render when the layouts happen to match. Every `Some` pipeline slot
    /// needs exactly one bind group (wgpu's `MissingBindGroup` check); a `None`
    /// slot (empty group) must have none. Runs on the generated, flat references,
    /// so it sees through graph boundaries.
    /// See `115-Bind Groups and Layouts as IR Nodes.md` and
    /// `121-Render Pass Bind Group Indices.md`.
    fn verify_render_pass_bind_groups(
        &self,
        pipeline: &InputPin<DtyRenderPipeline>,
        bind_groups: &[(u32, InputPin<DtyBindGroup>)],
    ) -> Result<()> {
        let OutputPinRef::Operation { op, .. } = pipeline.from else {
            return Err(internal_error!(
                "a render pass's 'pipeline' pin must be fed by a RenderPipeline"
            ));
        };
        let Operation::RenderPipeline(pipeline_op) = &self.out.operations[op.0] else {
            return Err(internal_error!(
                "a render pass's 'pipeline' pin must be fed by a RenderPipeline"
            ));
        };
        let mut covered = vec![false; pipeline_op.bind_group_layouts.len()];
        for (group_index, bind_group_pin) in bind_groups {
            let slot = *group_index as usize;
            let OutputPinRef::Operation { op, .. } = bind_group_pin.from else {
                return Err(internal_error!(
                    "a render pass's bind-group pins must be fed by BindGroups"
                ));
            };
            let Operation::BindGroup(bind_group_op) = &self.out.operations[op.0] else {
                return Err(internal_error!(
                    "a render pass's bind-group pins must be fed by BindGroups"
                ));
            };
            let Some(Some(layout)) = pipeline_op.bind_group_layouts.get(slot) else {
                return Err(internal_error!(
                    "the render pass sets a bind group at group {group_index}, but its pipeline links no layout there (out of range or an empty group)"
                ));
            };
            if covered[slot] {
                return Err(internal_error!(
                    "the render pass sets two bind groups at group {group_index}"
                ));
            }
            covered[slot] = true;
            if bind_group_op.layout.from != layout.from {
                return Err(internal_error!(
                    "the render pass's bind group at group {group_index} was built on a different layout than the one its pipeline links there - the group index is wrong, or the bind group and pipeline don't share their layout node"
                ));
            }
        }
        for (slot, layout) in pipeline_op.bind_group_layouts.iter().enumerate() {
            if layout.is_some() && !covered[slot] {
                return Err(internal_error!(
                    "the pipeline links a bind group layout at group {slot} but the render pass sets no bind group there"
                ));
            }
        }
        Ok(())
    }
}

/// The generated form of a freshly-added operation (its outputs are addressed by
/// index on the one `OpIndex`).
fn op_ref(op: OpIndex) -> GeneratedNode {
    GeneratedNode::Operation(op)
}

/// Whether a node codegens to an operation (vs. a source). Drives the pre-pass that
/// force-adds every operation in node order; sources are added on reference.
fn is_operation(node: &IrNode) -> bool {
    // Exhaustive (no `_`) so a new node variant forces a deliberate choice here.
    match node {
        IrNode::RenderPass(_)
        | IrNode::ComputePass(_)
        | IrNode::ComputePipeline(_)
        | IrNode::FrameHistoryRead(_)
        | IrNode::FrameHistoryWrite(_)
        | IrNode::ShaderModule(_)
        | IrNode::BindGroupLayout(_)
        | IrNode::BindGroup(_)
        | IrNode::Sampler(_)
        | IrNode::RenderPipeline(_)
        | IrNode::FlatColorImage(_)
        | IrNode::UninitializedDepth(_)
        | IrNode::UninitializedImage(_)
        | IrNode::ColorAttachment(_)
        | IrNode::DepthStencilAttachment(_)
        | IrNode::LoadFile(_)
        | IrNode::EmbeddedFile(_)
        | IrNode::DecodeImage(_)
        | IrNode::VertexBuffer(_)
        | IrNode::IndexBuffer(_)
        | IrNode::UniformBuffer(_)
        | IrNode::MathExpression(_)
        | IrNode::FloatToText(_)
        | IrNode::TextTemplate(_)
        | IrNode::ParseFont(_)
        | IrNode::ParseString(_)
        | IrNode::PlainTextToRichText(_)
        | IrNode::MarkdownToRichText(_)
        | IrNode::AnimateTextFall(_)
        | IrNode::AnimateTextRotate(_)
        | IrNode::AnimateTextScale(_)
        | IrNode::ShapeText(_)
        | IrNode::GenerateGlyphAtlas(_)
        | IrNode::TextMesher(_)
        | IrNode::ResizeImage(_)
        | IrNode::ImageSize(_)
        | IrNode::ImageSizeComponent(_)
        | IrNode::ImageSizeFromComponents(_)
        | IrNode::MultiChannelBufferToImage(_)
        | IrNode::Convert(_)
        | IrNode::ConvertTimeToFloat(_)
        | IrNode::ConvertFloatToInt(_)
        | IrNode::Switcher(_)
        | IrNode::OrbitCamera(_)
        | IrNode::AudioInput(_)
        | IrNode::Fft(_)
        | IrNode::AudioVolume(_)
        | IrNode::PerChannel(_)
        | IrNode::Call(_)
        | IrNode::VideoPlayer(_) => true,
        IrNode::Constant(_)
        | IrNode::Variable(_)
        | IrNode::RenderSize(_)
        | IrNode::CurrentDate(_)
        | IrNode::GraphInput(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Signature;
    use crate::compile::compile;
    use crate::data_graph::DataGraph;
    use crate::data_graph::ErasedDataNode;
    use std::sync::Arc;
    use values::prelude::{BoolValue, ColorValue, FloatValue, IntValue, PathValue, TimeValue};
    use variables::prelude::VariableId;

    /// A minimal render pass writing into `attachment_images` (one color
    /// attachment per producer, in order), returning its `OutputPins`. Shader
    /// source is never compiled by `codegen`, so a placeholder suffices.
    fn add_render_pass(
        graph: &mut IrGraph,
        attachment_images: Vec<OutputPin<TypedAtConstruction>>,
    ) -> OutputPins {
        let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = attachment_images
                .iter()
                .map(|_| wgpu::TextureFormat::Rgba8Unorm.into())
                .collect();
            pipeline.vertex_shader.connect(vertex);
            pipeline.fragment_shader.connect(fragment);
            graph.add_node(pipeline)
        };

        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
        for (index, image) in attachment_images.into_iter().enumerate() {
            let mut color_attachment = DtnColorAttachment::new();
            color_attachment.image.connect(image).unwrap();
            render_pass.add_color_attachment(
                format!("attachment_{index}"),
                graph.add_node(color_attachment),
            );
        }
        graph.add_node(render_pass)
    }

    fn add_uninitialized_image(graph: &mut IrGraph) -> OutputPin<TypedAtConstruction> {
        let mut uninit = DtnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
        uninit.size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(uninit).into_output_pin()
    }

    /// Give a hand-built test pass one color attachment (a scratch image) so it
    /// has an output to expose.
    fn attach_color_attachment(graph: &mut IrGraph, render_pass: &mut DtnRenderPass) {
        let image = add_uninitialized_image(graph);
        let mut color_attachment = DtnColorAttachment::new();
        color_attachment.image.connect(image).unwrap();
        render_pass.add_color_attachment("color", graph.add_node(color_attachment));
    }

    /// An *absent* `vertex_end` is legal - the pass counts its buffers at
    /// execute - but a pin that was added and left unplugged is a forgotten
    /// connection, which is always a codegen error.
    #[test]
    fn render_pass_with_unplugged_vertex_end_errors() {
        let mut graph = IrGraph::new();
        let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
            pipeline.vertex_shader.connect(vertex);
            pipeline.fragment_shader.connect(fragment);
            graph.add_node(pipeline)
        };
        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        attach_color_attachment(&mut graph, &mut render_pass);
        render_pass.vertex_end = Some(crate::pin::InputPin::new("vertex_end"));
        let pass = graph.add_node(render_pass);
        graph.set_output(pass.output_pin().unwrap());
        assert!(codegen(&graph).is_err());
    }

    /// Index of the single operation matching `matches`; panics on 0 or 2+.
    fn op_index_where(function: &Function, matches: impl Fn(&Operation) -> bool) -> usize {
        let indices: Vec<usize> = function
            .operations
            .iter()
            .enumerate()
            .filter_map(|(index, op)| matches(op).then_some(index))
            .collect();
        assert_eq!(indices.len(), 1, "expected exactly one matching operation");
        indices[0]
    }

    /// Consuming a multi-output node's second output resolves to the generated
    /// op's output index 1 (guards `OutputPins::producer` + `resolve_pin_ref`).
    #[test]
    fn consuming_a_second_output_addresses_output_index_1() {
        let mut graph = IrGraph::new();
        let image_a = add_uninitialized_image(&mut graph);
        let image_b = add_uninitialized_image(&mut graph);
        let pass = add_render_pass(&mut graph, vec![image_a, image_b]);
        graph.set_output(pass.output_pin_named("attachment_1").unwrap());

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let pass_op = op_index_where(function, |op| matches!(op, Operation::RenderPass(_)));
        assert_eq!(
            function.output,
            Some(OutputPinRef::Operation {
                op: OpIndex(pass_op),
                output: 1
            })
        );
    }

    /// Codegen never rewrites the wiring for in-place mutation: a producer
    /// shared between a render pass's attachment and another reader codegens with
    /// both consumers referencing it directly. Correctness is the runtime's job:
    /// the pass renders into an attachment in place only when it holds it alone,
    /// into a copy otherwise (see `225-Ownership and In-Place Writes.md`).
    #[test]
    fn shared_producer_feeds_all_consumers_directly() {
        let mut graph = IrGraph::new();
        let image = add_uninitialized_image(&mut graph);
        let pass = add_render_pass(&mut graph, vec![image]);
        // Another reader of the same image.
        graph.add_node(DtnImageSize::new(image));
        graph.set_output(pass.output_pin_named("attachment_0").unwrap());

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let uninit = op_index_where(function, |op| {
            matches!(op, Operation::UninitializedImage(_))
        });
        let uninit_ref = OutputPinRef::Operation {
            op: OpIndex(uninit),
            output: 0,
        };
        let attachment = op_index_where(function, |op| matches!(op, Operation::ColorAttachment(_)));
        let Operation::ColorAttachment(color_attachment) = &function.operations[attachment] else {
            unreachable!()
        };
        assert_eq!(color_attachment.image.from, uninit_ref);
        let image_size = op_index_where(function, |op| matches!(op, Operation::ImageSize(_)));
        let Operation::ImageSize(image_size_op) = &function.operations[image_size] else {
            unreachable!()
        };
        assert_eq!(image_size_op.image.from, uninit_ref);
    }

    /// The typed convert builder returns a statically-typed handle and codegens
    /// to an `OpConvert` targeting its `To`, fed by the resolved producer.
    #[test]
    fn convert_node_codegens_with_its_target_type() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(test_variable("s", DataType::ImageSize));
        let mut convert = DtnConvertTo::<DtyVec2>::new_from(DataType::ImageSize);
        convert.input.connect(producer).unwrap();
        let converted: OutputPin<DtyVec2> = graph.add_node(convert);
        graph.set_output(converted);
        let module = codegen(&graph).unwrap();
        let function = module.entry_function();
        let convert = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::Convert(convert) => Some(convert),
                _ => None,
            })
            .expect("expected a Convert operation");
        assert_eq!(convert.to, DataType::Vec2);
    }

    /// The dedicated Time -> Float node carries its component/unit config into
    /// its generated op.
    #[test]
    fn convert_time_to_float_codegens_with_its_config() {
        let mut graph = IrGraph::new();
        let time = graph.add_node(test_variable("t", DataType::Time));
        let node = {
            let mut node =
                DtnConvertTimeToFloat::new(TimeComponent::DeltaTime, TimeUnit::Milliseconds);
            node.time.connect(time).unwrap();
            graph.add_node(node)
        };
        graph.set_output(node);
        let module = codegen(&graph).unwrap();
        let function = module.entry_function();
        let convert = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::ConvertTimeToFloat(convert_time_to_float) => Some(convert_time_to_float),
                _ => None,
            })
            .expect("expected a ConvertTimeToFloat operation");
        assert!(matches!(convert.component, TimeComponent::DeltaTime));
        assert!(matches!(convert.unit, TimeUnit::Milliseconds));
    }

    /// An unsupported `from -> to` pair is rejected at codegen time.
    #[test]
    fn unsupported_conversion_fails_to_codegen() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(test_variable("x", DataType::Float));
        let mut convert = DtnConvertTo::<DtyMat4>::new_from(DataType::Float);
        convert.input.connect(producer).unwrap();
        let converted = graph.add_node(convert);
        graph.set_output(converted);
        assert!(codegen(&graph).is_err());
    }

    /// A declared variable of `data_type`, at its type's default value - for
    /// tests that just need a value producer. Returns the node rather than
    /// inserting it, so either graph type can take it.
    fn test_variable(id: &str, data_type: DataType) -> DtnVariableDyn {
        let value = data_type
            .default_metadata()
            .expect("a value data type")
            .with_default_value();
        DtnVariableDyn::declared(
            VariableId(id.to_owned()),
            data_type,
            variables::prelude::NamedVariable {
                name: id.to_owned(),
                value,
            },
        )
    }

    /// The point of `AddressedOutputs` taking the node: a dynamically-typed
    /// source hands back the *same* single typed producer whichever graph it
    /// goes into - the `DataGraph` rebuilds it from the node, since the address
    /// alone can't say what type it is.
    #[test]
    fn a_dyn_source_gets_the_same_handle_from_either_graph() {
        let node = test_variable("v", DataType::Color);

        let mut ir_graph = IrGraph::new();
        let from_ir_graph = ir_graph.add_node(node.clone());

        let mut data_graph = DataGraph::new();
        let from_data_graph = data_graph.add_node(node);

        assert_eq!(from_ir_graph.data_type(), DataType::Color);
        assert_eq!(from_data_graph.data_type(), DataType::Color);
        assert_eq!(from_ir_graph.address, from_data_graph.address);
    }

    /// A constant is the odd one out of the three dynamic sources: it stores no
    /// `data_type`, deriving it from the `Value` instead - so it is the case
    /// where `DynOutputNode` earns its keep, and it still codegens to the same
    /// `Source::Constant` the typed `DtnConstant<V>` produces.
    #[test]
    fn a_dyn_constant_matches_its_typed_form() {
        let value = ColorValue::new(1., 0., 1., 1.);

        let typed = {
            let mut graph = IrGraph::new();
            let constant = graph.add_node(DtnConstant::new(value));
            graph.set_output(constant);
            graph
        };
        let dynamic = {
            let mut graph = IrGraph::new();
            let constant = graph.add_node(DtnConstantDyn::new(value.into_value()));
            assert_eq!(constant.data_type(), DataType::Color);
            graph.set_output(constant);
            graph
        };

        assert_eq!(
            format!("{:?}", codegen(&typed).unwrap().entry_function().sources),
            format!("{:?}", codegen(&dynamic).unwrap().entry_function().sources),
        );
    }

    /// A scene: a flat colour of the named variable, filling the render size.
    fn scene_declaring(variable: &str) -> DataGraph {
        let mut scene = DataGraph::new();
        let mut flat_color = DtnFlatColorImage::new();
        flat_color.size.connect(scene.add_node(DtnRenderSize));
        flat_color.color.connect(
            scene
                .add_node(test_variable(variable, DataType::Color))
                .try_typed::<DtyColor>()
                .unwrap(),
        );
        let image = scene.add_node(flat_color);
        scene.set_output(image);
        scene
    }

    /// A switcher with its control pins plugged, ready for a caller to add
    /// scenes and a transition. The pins are constants rather than variables:
    /// what a graph wires into them is the frontend's business, and a test of
    /// codegen should not depend on that policy.
    fn switcher_in(graph: &mut DataGraph) -> DtnSwitcher {
        let mut switcher = DtnSwitcher::new();
        switcher
            .active_scene
            .connect(graph.add_node(DtnConstant::new(IntValue(0))));
        switcher
            .reset_time_on_scene_change
            .connect(graph.add_node(DtnConstant::new(BoolValue(false))));
        switcher
    }

    /// A switcher with a transition, and the two pins that came with it wired.
    /// They are reached by name because the node builds them rather than
    /// declaring them as fields - see `DtnSwitcher::set_transition`.
    fn with_transition(
        switcher: &mut DtnSwitcher,
        graph: &mut DataGraph,
        transition: Box<dyn ErasedDataNode>,
    ) -> Result<()> {
        switcher.set_transition(Some(transition));
        let time = graph.add_node(DtnConstant::new(TimeValue::ZERO));
        let duration = graph.add_node(DtnConstant::new(FloatValue(1.0)));
        switcher.input_pin("time")?.connect(time)?;
        switcher
            .input_pin("transition_duration")?
            .connect(duration)?;
        Ok(())
    }

    /// The regression the declaration-on-the-node design exists to prevent: a
    /// *gated* unit's body may declare variables, and they land on that unit's
    /// own function - reachable from the root, but not hoisted into it.
    #[test]
    fn a_gated_units_variables_land_on_its_own_function() {
        let mut graph = DataGraph::new();
        let mut switcher = switcher_in(&mut graph);
        switcher.subgraphs = vec![Box::new(scene_declaring("scene color"))];
        let switcher = graph.add_node(switcher);
        graph.set_output(switcher);

        let module = compile(Box::new(graph)).unwrap();
        let function = module.entry_function();

        assert!(
            !function
                .variables
                .iter()
                .any(|(id, _)| id.as_str() == "scene color"),
            "the scene's variable belongs to the scene's unit, not the parent's"
        );
        assert!(
            module
                .all_variables()
                .unwrap()
                .iter()
                .any(|(id, _)| id.as_str() == "scene color"),
            "and it is reachable from the root, for seeding the blackboard"
        );
    }

    /// A transition is a gated unit like a scene: compiled separately, and its
    /// variables stay on its own function rather than being hoisted into the
    /// parent's. What it is *handed* - two images and a progress - is enforced
    /// by `verify_signature`, which the next test covers.
    #[test]
    fn a_transition_compiles_to_its_own_unit() {
        let mut graph = DataGraph::new();
        let mut switcher = switcher_in(&mut graph);
        switcher.subgraphs = vec![
            Box::new(scene_declaring("first")),
            Box::new(scene_declaring("second")),
        ];
        with_transition(&mut switcher, &mut graph, Box::new(transition_body())).unwrap();
        let switcher = graph.add_node(switcher);
        graph.set_output(switcher);

        let module = compile(Box::new(graph)).unwrap();
        let function = module.entry_function();

        let switcher_op = function
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::Switcher(switcher) => Some(switcher),
                _ => None,
            })
            .expect("the switcher is an operation of the root unit");
        assert!(
            switcher_op.transition.is_some(),
            "the transition compiled into a unit of its own"
        );
        assert!(
            function.variables.is_empty(),
            "neither the scenes' nor the transition's variables reach the parent"
        );
    }

    /// A transition that does not take (image, image, float) would be handed
    /// arguments it cannot read, so it is refused at compile time rather than
    /// failing per-frame.
    #[test]
    fn a_transition_with_the_wrong_signature_is_rejected() {
        let mut graph = DataGraph::new();
        let mut switcher = switcher_in(&mut graph);
        switcher.subgraphs = vec![Box::new(scene_declaring("only scene"))];
        // A scene, not a transition: it takes no parameters at all.
        with_transition(
            &mut switcher,
            &mut graph,
            Box::new(scene_declaring("wrong shape")),
        )
        .unwrap();
        let switcher = graph.add_node(switcher);
        graph.set_output(switcher);

        assert!(compile(Box::new(graph)).is_err());
    }

    /// `(startImage, endImage, progress) -> image`, a placeholder pass drawing
    /// over `startImage` - enough to exercise the unit boundary, where the
    /// picture is the snapshot suite's business.
    fn transition_body() -> DataGraph {
        let mut transition = DataGraph::new();
        let start = transition.add_input::<DtyImage>("startImage");
        transition.add_input::<DtyImage>("endImage");
        transition.add_input::<DtyFloat>("progress");
        let vertex = transition.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = transition.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
            pipeline.vertex_shader.connect(vertex);
            pipeline.fragment_shader.connect(fragment);
            transition.add_node(pipeline)
        };
        let mut color_attachment = DtnColorAttachment::new();
        color_attachment.image.connect(start);
        let color_attachment = transition.add_node(color_attachment);
        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.set_vertex_end(transition.add_node(DtnConstant::new(IntValue(3))));
        render_pass.add_color_attachment("attachment_0", color_attachment);
        let drawn = transition.add_node(render_pass);
        transition.set_output(drawn.output_pin().unwrap());
        transition
    }

    /// Two nodes declaring one variable in the same unit is a compiler bug - one
    /// producer fans out to both consumers instead.
    #[test]
    fn declaring_one_variable_twice_in_a_unit_errors() {
        let mut graph = IrGraph::new();
        let first = flat_color_of_variable(&mut graph, "dup");
        flat_color_of_variable(&mut graph, "dup");
        graph.set_output(first);
        assert!(codegen(&graph).is_err());
    }

    /// A flat-color image driven by a colour variable named `id` - an operation
    /// (so codegen always visits it) that reads exactly one variable.
    fn flat_color_of_variable(graph: &mut IrGraph, id: &str) -> OutputPin<DtyImage> {
        let color = graph.add_node(test_variable(id, DataType::Color));
        let size = graph.add_node(DtnRenderSize);
        let mut flat = DtnFlatColorImage::new();
        flat.color.connect(color).unwrap();
        flat.size.connect(size);
        graph.add_node(flat)
    }

    /// A generator unit (no parameters, one Image out) - what a frame-history
    /// fallback needs.
    fn transparent_generator() -> DataGraph {
        let mut graph = DataGraph::new();
        let color = graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 0.)));
        let size = graph.add_node(DtnRenderSize);
        let mut flat = DtnFlatColorImage::new();
        flat.color.connect(color);
        flat.size.connect(size);
        let out = graph.add_node(flat);
        graph.set_output(out);
        graph
    }

    /// A `FrameHistoryWrite` capturing a produced image and a `FrameHistoryRead`
    /// serving it back both codegen to operations sharing the buffer id; the read's
    /// fallback codegens to its own nested sub-sequence.
    #[test]
    fn codegens_frame_history_read_and_write() {
        let mut graph = IrGraph::new();
        let history_id = FrameHistoryId(0);

        let read = {
            let mut read = DtnFrameHistoryRead::new(history_id, transparent_generator());
            read.frames_ago
                .connect(graph.add_node(DtnConstant::new(IntValue(1))));
            graph.add_node(read)
        };

        let color = graph.add_node(DtnConstant::new(ColorValue::new(1., 0., 0., 1.)));
        let produced = {
            let mut produced = DtnFlatColorImage::new();
            produced.color.connect(color);
            produced.size.connect(graph.add_node(DtnRenderSize));
            graph.add_node(produced)
        };

        let mut write = DtnFrameHistoryWrite::new(history_id, 2);
        write.image.connect(produced);
        graph.add_node(write); // a sink; force-resolved as an operation

        graph.set_output(read);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let history_write = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::FrameHistoryWrite(frame_history_write) => Some(frame_history_write),
                _ => None,
            })
            .expect("expected a FrameHistoryWrite operation");
        assert_eq!(history_write.history_id, history_id);
        assert_eq!(history_write.max_frames_ago, 2);

        let history_read = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::FrameHistoryRead(frame_history_read) => Some(frame_history_read),
                _ => None,
            })
            .expect("expected a FrameHistoryRead operation");
        assert_eq!(history_read.history_id, history_id);
        // The fallback is a function of the module, with its own output.
        let fallback = module.function(history_read.fallback).unwrap();
        assert!(fallback.output.is_some());
        assert!(
            fallback
                .operations
                .iter()
                .any(|op| matches!(op, Operation::FlatColorImage(_)))
        );
    }

    /// Two rings named distinctly stay distinct after a subgraph is inlined into
    /// its parent (both run in one call, with one ring store). Ids are derived
    /// from what the ring *is*, so nesting can't collide them and nothing has to
    /// offset them per inline.
    #[test]
    fn frame_history_ids_stay_distinct_across_a_nested_data_graph() {
        // Inner generator: owns a ring and writes to it.
        let inner_id = FrameHistoryId::stable("test", "inner");
        let mut inner = DataGraph::new();
        let inner_read = {
            let mut inner_read = DtnFrameHistoryRead::new(inner_id, transparent_generator());
            inner_read
                .frames_ago
                .connect(inner.add_node(DtnConstant::new(IntValue(1))));
            inner.add_node(inner_read)
        };
        let mut inner_write = DtnFrameHistoryWrite::new(inner_id, 2);
        inner_write.image.connect(inner_read);
        inner.add_node(inner_write);
        inner.set_output(inner_read);

        // Parent: its own ring, and it inlines `inner`.
        let parent_id = FrameHistoryId::stable("test", "parent");
        assert_ne!(inner_id, parent_id);
        let mut parent = IrGraph::new();
        let parent_read = {
            let mut parent_read = DtnFrameHistoryRead::new(parent_id, transparent_generator());
            parent_read
                .frames_ago
                .connect(parent.add_node(DtnConstant::new(IntValue(1))));
            parent.add_node(parent_read)
        };
        let mut parent_write = DtnFrameHistoryWrite::new(parent_id, 2);
        parent_write.image.connect(parent_read);
        parent.add_node(parent_write);
        let subgraph = parent.add_node(inner).unwrap();
        parent.set_output(subgraph.output_pin().unwrap());

        let module = codegen(&parent).unwrap();
        let function = module.entry_function();

        let history_ids: Vec<u64> = function
            .operations
            .iter()
            .filter_map(|op| match op {
                Operation::FrameHistoryWrite(frame_history_write) => {
                    Some(frame_history_write.history_id.0)
                }
                _ => None,
            })
            .collect();
        assert_eq!(history_ids.len(), 2, "both writes should be present");
        assert_ne!(
            history_ids[0], history_ids[1],
            "ids from one ctx stay distinct through inlining"
        );
    }

    /// Constant sources fold into the pool; the operation references them, and
    /// the decode operation is the sequence output.
    #[test]
    fn codegens_a_constant_fed_load_file_and_decode() {
        let mut graph = IrGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new("a.png")));
        let file = {
            let mut load_file = DtnLoadFile::new();
            load_file.label = Some("load".to_owned());
            load_file.path.connect(path);
            graph.add_node(load_file)
        };
        let decode = {
            let mut decode = DtnDecodeImage::new();
            decode.data.connect(file);
            graph.add_node(decode)
        };
        graph.set_output(decode);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let load_op = op_index_where(function, |op| matches!(op, Operation::LoadFile(_)));
        let decode_op = op_index_where(function, |op| matches!(op, Operation::DecodeImage(_)));

        assert_eq!(
            function.sources.len(),
            1,
            "the path constant folded into the pool"
        );
        let Operation::LoadFile(load) = &function.operations[load_op] else {
            unreachable!()
        };
        assert_eq!(load.path.from, OutputPinRef::Source(SourceIndex(0)));
        let Operation::DecodeImage(decode) = &function.operations[decode_op] else {
            unreachable!()
        };
        assert_eq!(
            decode.data.from,
            OutputPinRef::Operation {
                op: OpIndex(load_op),
                output: 0
            },
            "the decode reads the file it was wired to"
        );
        assert_eq!(
            function.output,
            Some(OutputPinRef::Operation {
                op: OpIndex(decode_op),
                output: 0
            })
        );
    }

    #[test]
    fn unplugged_pin_is_an_error() {
        let mut graph = IrGraph::new();
        let load = graph.add_node(DtnLoadFile::new());
        graph.set_output(load);
        assert!(codegen(&graph).is_err());
    }

    /// The shader -> pipeline -> render-pass chain codegens so the render pass's
    /// `pipeline` pin references a `RenderPipeline` op, whose two shader pins
    /// reference `ShaderModule` ops.
    #[test]
    fn codegens_shader_pipeline_render_pass_chain() {
        use runtime::operations::prelude::ShaderStage;
        use runtime::operations::wgpu;

        let mut graph = IrGraph::new();
        let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));

        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
            pipeline.vertex_shader.connect(vertex);
            pipeline.fragment_shader.connect(fragment);
            graph.add_node(pipeline)
        };

        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
        attach_color_attachment(&mut graph, &mut render_pass);
        let pass = graph.add_node(render_pass);
        graph.set_output(pass.output_pin().unwrap());

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        // The render pass's pipeline pin -> a RenderPipeline op.
        let render_pass_op = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::RenderPass(render_pass) => Some(render_pass),
                _ => None,
            })
            .expect("expected a RenderPass operation");
        let OutputPinRef::Operation {
            op: pipeline_op, ..
        } = render_pass_op.pipeline.from
        else {
            panic!("pipeline pin should be fed by an operation");
        };
        let Operation::RenderPipeline(render_pipeline) = &function.operations[pipeline_op.0] else {
            panic!("pipeline pin should reference a RenderPipeline op");
        };

        // The pipeline's two shader pins -> ShaderModule ops.
        for shader_pin in [
            render_pipeline.vertex_shader.from,
            render_pipeline.fragment_shader.from,
        ] {
            let OutputPinRef::Operation { op, .. } = shader_pin else {
                panic!("shader pin should be fed by an operation");
            };
            assert!(matches!(
                function.operations[op.0],
                Operation::ShaderModule(_)
            ));
        }
    }

    fn ubo_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }
    }

    fn texture_layout_entry(
        binding: u32,
        sample_type: wgpu::TextureSampleType,
    ) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                multisampled: false,
                view_dimension: wgpu::TextureViewDimension::D2,
                sample_type,
            },
            count: None,
        }
    }

    /// An empty-block uniform-buffer node - a minimal `UniformBuffer` producer to
    /// feed a bind group's UBO entry pin.
    fn empty_ubo(graph: &mut IrGraph) -> OutputPin<DtyUniformBuffer> {
        graph.add_node(DtnUniformBuffer::new(UboLayout {
            size: 16,
            fields: vec![],
        }))
    }

    /// A `FlatColorImage` producer to feed a bind group's texture entry pin.
    fn flat_color(graph: &mut IrGraph) -> OutputPin<DtyImage> {
        let color = graph.add_node(DtnConstant::new(ColorValue::new(1., 0., 0., 1.)));
        let mut flat = DtnFlatColorImage::new();
        flat.color.connect(color);
        flat.size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(flat)
    }

    /// The layout -> {pipeline, bind group} -> render pass chain codegens with the
    /// pins wired through: the pipeline's layout pin and the bind group's layout
    /// pin reference the *same* `BindGroupLayout` op (shared by identity), the
    /// render pass's bind-group pin references the `BindGroup` op, and the bind
    /// group's entries come out in layout order with baked binding numbers -
    /// even though the entry pins were wired in the reverse order.
    #[test]
    fn codegens_bind_group_layout_and_bind_group_chain() {
        use runtime::operations::prelude::ShaderStage;

        let mut graph = IrGraph::new();
        let layout = graph.add_node(DtnBindGroupLayout {
            label: None,
            layout: BindGroupLayoutDesc {
                entries: vec![
                    ubo_layout_entry(0),
                    texture_layout_entry(1, wgpu::TextureSampleType::Float { filterable: true }),
                ],
            },
        });

        let ubo = empty_ubo(&mut graph);
        let texture = flat_color(&mut graph);
        let bind_group = {
            let mut bind_group = DtnBindGroup::new();
            bind_group.layout.connect(layout);
            // Reverse of the layout order; the layout drives the output.
            bind_group.add_entry(1, "tex", texture);
            bind_group.add_entry(0, "ubo", ubo);
            graph.add_node(bind_group)
        };

        let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
            pipeline.add_bind_group_layout(0, layout);
            pipeline.vertex_shader.connect(vertex);
            pipeline.fragment_shader.connect(fragment);
            graph.add_node(pipeline)
        };

        let mut render_pass = DtnRenderPass::new();
        render_pass.add_bind_group(0, bind_group);
        render_pass.pipeline.connect(pipeline);
        render_pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
        attach_color_attachment(&mut graph, &mut render_pass);
        let pass = graph.add_node(render_pass);
        graph.set_output(pass.output_pin().unwrap());

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let render_pass_op = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::RenderPass(render_pass) => Some(render_pass),
                _ => None,
            })
            .expect("expected a RenderPass operation");
        assert_eq!(render_pass_op.bind_groups.len(), 1);
        assert_eq!(
            render_pass_op.bind_groups[0].0, 0,
            "the bind group carries its @group index"
        );
        let OutputPinRef::Operation {
            op: bind_group_op, ..
        } = render_pass_op.bind_groups[0].1.from
        else {
            panic!("bind-group pin should be fed by an operation");
        };
        let Operation::BindGroup(bind_group_op) = &function.operations[bind_group_op.0] else {
            panic!("bind-group pin should reference a BindGroup op");
        };

        // Entries follow the layout order with baked binding numbers, and each
        // resolved to the right resource kind.
        assert!(matches!(
            &bind_group_op.entries[..],
            [
                BindGroupEntryDesc {
                    binding: 0,
                    resource: BindingResourceDesc::UniformBuffer(_),
                },
                BindGroupEntryDesc {
                    binding: 1,
                    resource: BindingResourceDesc::Texture(_),
                },
            ]
        ));

        // The bind group's layout pin and the pipeline's layout pin reference
        // the same BindGroupLayout op.
        let render_pipeline = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::RenderPipeline(render_pipeline) => Some(render_pipeline),
                _ => None,
            })
            .expect("expected a RenderPipeline operation");
        assert_eq!(render_pipeline.bind_group_layouts.len(), 1);
        assert_eq!(
            Some(bind_group_op.layout.from),
            render_pipeline.bind_group_layouts[0]
                .as_ref()
                .map(|pin| pin.from)
        );
        let OutputPinRef::Operation { op: layout_op, .. } = bind_group_op.layout.from else {
            panic!("layout pin should be fed by an operation");
        };
        assert!(matches!(
            function.operations[layout_op.0],
            Operation::BindGroupLayout(_)
        ));
    }

    /// Each render-pass bind group carries the `@group(N)` it is set at;
    /// codegen asserts the bind group at group N sits on the *same* layout op
    /// its pipeline links there, every non-empty group is covered exactly once,
    /// and nothing is set at an empty/out-of-range group - so a wrong index
    /// fails at codegen instead of as a late wgpu device error (or a silent
    /// wrong render). The Vec order itself is irrelevant.
    #[test]
    fn render_pass_bind_groups_mismatching_pipeline_layouts_error() {
        use runtime::operations::prelude::ShaderStage;

        // Each entry selects which of the prepared bind groups the pass sets,
        // at the group index its table row states.
        // Rows: 0 -> group 0 (layout linked), 1 -> group 1 (layout linked),
        // 2 -> group 1 (built on an identical twin layout the pipeline does NOT
        // link), 3 -> group 2 (out of the pipeline's range).
        let build = |bind_groups: &[usize]| {
            let mut graph = IrGraph::new();
            let layout_configs = [(0u32, "ubo0"), (1, "ubo1"), (1, "ubo1"), (2, "ubo2")];
            let layouts: Vec<_> = layout_configs
                .iter()
                .map(|_| {
                    graph.add_node(DtnBindGroupLayout {
                        label: None,
                        layout: BindGroupLayoutDesc {
                            entries: vec![ubo_layout_entry(0)],
                        },
                    })
                })
                .collect();
            let ubo = empty_ubo(&mut graph);
            let groups: Vec<_> = layout_configs
                .iter()
                .zip(&layouts)
                .map(|(&(_, name), layout)| {
                    let mut bind_group = DtnBindGroup::new();
                    bind_group.layout.connect(*layout);
                    bind_group.add_entry(0, name, ubo);
                    graph.add_node(bind_group)
                })
                .collect();
            let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
            let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
            let pipeline = {
                let mut pipeline = DtnRenderPipeline::new();
                pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
                pipeline.add_bind_group_layout(0, layouts[0]);
                pipeline.add_bind_group_layout(1, layouts[1]);
                pipeline.vertex_shader.connect(vertex);
                pipeline.fragment_shader.connect(fragment);
                graph.add_node(pipeline)
            };
            let mut render_pass = DtnRenderPass::new();
            for &which in bind_groups {
                render_pass.add_bind_group(layout_configs[which].0, groups[which]);
            }
            render_pass.pipeline.connect(pipeline);
            render_pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
            attach_color_attachment(&mut graph, &mut render_pass);
            let pass = graph.add_node(render_pass);
            graph.set_output(pass.output_pin().unwrap());
            codegen(&graph)
        };

        assert!(build(&[0, 1]).is_ok());
        assert!(build(&[1, 0]).is_ok()); // Vec order is irrelevant
        assert!(build(&[0, 2]).is_err()); // group 1's bind group sits on a twin layout, not the linked one
        assert!(build(&[0]).is_err()); // group 1 (non-empty) left without a bind group
        assert!(build(&[0, 1, 1]).is_err()); // two bind groups at group 1
        assert!(build(&[0, 1, 3]).is_err()); // group 2 out of the pipeline's range
    }

    /// An empty group is a `None` hole in the pipeline's layout slots: the
    /// render pass needs no bind group there (and may not set one), and the
    /// carried group indices land past the hole.
    #[test]
    fn render_pass_skips_an_empty_group_hole() {
        use runtime::operations::prelude::ShaderStage;

        let build = |bind_at_hole: bool| {
            let mut graph = IrGraph::new();
            let mut ubo_layout = || {
                graph.add_node(DtnBindGroupLayout {
                    label: None,
                    layout: BindGroupLayoutDesc {
                        entries: vec![ubo_layout_entry(0)],
                    },
                })
            };
            let layout0 = ubo_layout();
            let layout1 = ubo_layout();
            let layout2 = ubo_layout();
            let ubo = empty_ubo(&mut graph);
            let bind_group0 = {
                let mut bind_group = DtnBindGroup::new();
                bind_group.layout.connect(layout0);
                bind_group.add_entry(0, "ubo0", ubo);
                graph.add_node(bind_group)
            };
            // Sits at the pipeline's empty group 1 - only set when bind_at_hole.
            let bind_group1 = {
                let mut bind_group = DtnBindGroup::new();
                bind_group.layout.connect(layout1);
                bind_group.add_entry(0, "ubo1", ubo);
                graph.add_node(bind_group)
            };
            let bind_group2 = {
                let mut bind_group = DtnBindGroup::new();
                bind_group.layout.connect(layout2);
                bind_group.add_entry(0, "ubo2", ubo);
                graph.add_node(bind_group)
            };
            let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
            let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
            let pipeline = {
                let mut pipeline = DtnRenderPipeline::new();
                pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
                // Group 1 is an empty hole.
                pipeline.add_bind_group_layout(0, layout0);
                pipeline.add_bind_group_layout(2, layout2);
                pipeline.vertex_shader.connect(vertex);
                pipeline.fragment_shader.connect(fragment);
                graph.add_node(pipeline)
            };
            let mut render_pass = DtnRenderPass::new();
            render_pass.add_bind_group(0, bind_group0);
            render_pass.add_bind_group(2, bind_group2);
            if bind_at_hole {
                render_pass.add_bind_group(1, bind_group1);
            }
            render_pass.pipeline.connect(pipeline);
            render_pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
            attach_color_attachment(&mut graph, &mut render_pass);
            let pass = graph.add_node(render_pass);
            graph.set_output(pass.output_pin().unwrap());
            codegen(&graph)
        };

        let module = build(false).unwrap();
        let render_pass_op = module
            .entry_function()
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::RenderPass(render_pass) => Some(render_pass),
                _ => None,
            })
            .expect("expected a RenderPass operation");
        let group_indices: Vec<u32> = render_pass_op
            .bind_groups
            .iter()
            .map(|(group_index, _)| *group_index)
            .collect();
        assert_eq!(group_indices, vec![0, 2]);

        assert!(build(true).is_err()); // setting a bind group at the hole errors
    }

    #[test]
    fn bind_group_missing_entry_errors() {
        let mut graph = IrGraph::new();
        let layout = graph.add_node(DtnBindGroupLayout {
            label: None,
            layout: BindGroupLayoutDesc {
                entries: vec![ubo_layout_entry(0)],
            },
        });
        let bind_group = {
            let mut bind_group = DtnBindGroup::new();
            bind_group.layout.connect(layout);
            graph.add_node(bind_group)
        };
        graph.set_output(bind_group);
        assert!(codegen(&graph).is_err());
    }

    /// An entry at a binding the layout doesn't declare errors, and so do two
    /// entries at one binding.
    #[test]
    fn bind_group_extraneous_entry_errors() {
        let build = |bindings: &[u32]| {
            let mut graph = IrGraph::new();
            let layout = graph.add_node(DtnBindGroupLayout {
                label: None,
                layout: BindGroupLayoutDesc {
                    entries: vec![ubo_layout_entry(0)],
                },
            });
            let ubo = empty_ubo(&mut graph);
            let bind_group = {
                let mut bind_group = DtnBindGroup::new();
                bind_group.layout.connect(layout);
                for &binding in bindings {
                    bind_group.add_entry(binding, format!("entry_{binding}"), ubo);
                }
                graph.add_node(bind_group)
            };
            graph.set_output(bind_group);
            codegen(&graph)
        };
        assert!(build(&[0]).is_ok());
        assert!(build(&[0, 1]).is_err()); // binding 1 undeclared
        assert!(build(&[0, 0]).is_err()); // two entries at binding 0
    }

    #[test]
    fn bind_group_kind_mismatch_errors() {
        let mut graph = IrGraph::new();
        let layout = graph.add_node(DtnBindGroupLayout {
            label: None,
            layout: BindGroupLayoutDesc {
                entries: vec![texture_layout_entry(
                    0,
                    wgpu::TextureSampleType::Float { filterable: true },
                )],
            },
        });
        let ubo = empty_ubo(&mut graph);
        let bind_group = {
            let mut bind_group = DtnBindGroup::new();
            bind_group.layout.connect(layout);
            bind_group.add_entry(0, "tex", ubo);
            graph.add_node(bind_group)
        };
        graph.set_output(bind_group);
        assert!(codegen(&graph).is_err());
    }

    /// The depth/color texture split survives to the op: a color image in a
    /// `texture_depth_2d` binding (and depth in a filterable-float one) errors,
    /// and a matched pair codegens to the matching resource variants.
    /// See `127-Depth Texture Type.md`.
    #[test]
    fn bind_group_depth_vs_color_texture_kind_is_checked() {
        enum Producer {
            Color,
            Depth,
        }
        let build = |sample_type: wgpu::TextureSampleType, producer: Producer| {
            let mut graph = IrGraph::new();
            let layout = graph.add_node(DtnBindGroupLayout {
                label: None,
                layout: BindGroupLayoutDesc {
                    entries: vec![texture_layout_entry(0, sample_type)],
                },
            });
            let bind_group = {
                let mut bind_group = DtnBindGroup::new();
                bind_group.layout.connect(layout);
                match producer {
                    Producer::Color => {
                        let image = flat_color(&mut graph);
                        bind_group.add_entry(0, "tex", image);
                    }
                    Producer::Depth => {
                        let mut depth =
                            DtnUninitializedDepth::new(wgpu::TextureFormat::Depth32Float);
                        depth.size.connect(graph.add_node(DtnRenderSize));
                        let depth = graph.add_node(depth);
                        bind_group.add_entry(0, "tex", depth);
                    }
                }
                graph.add_node(bind_group)
            };
            graph.set_output(bind_group);
            codegen(&graph)
        };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let depth = wgpu::TextureSampleType::Depth;
        assert!(build(float, Producer::Color).is_ok());
        assert!(build(depth, Producer::Depth).is_ok());
        assert!(build(depth, Producer::Color).is_err());
        assert!(build(float, Producer::Depth).is_err());

        // The matched pairs land on distinct resource variants.
        let module = build(depth, Producer::Depth).unwrap();
        let bind_group_op = module
            .entry_function()
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::BindGroup(bind_group) => Some(bind_group),
                _ => None,
            })
            .expect("expected a BindGroup operation");
        assert!(matches!(
            bind_group_op.entries[0].resource,
            BindingResourceDesc::DepthTexture(_)
        ));
    }

    /// Each value pin fills the layout field of the same name - pin order
    /// doesn't matter (here the pins are wired in the reverse of the fields).
    #[test]
    fn codegens_uniform_buffer_matching_fields_by_name() {
        let mut graph = IrGraph::new();
        let float_var = graph.add_node(test_variable("a", DataType::Float));
        let vec4_var = graph.add_node(test_variable("b", DataType::Vec4));

        let mut float_pin = ir::InputPin::new_typed("a", DataType::Float);
        float_pin.connect(float_var).unwrap();
        let mut vec4_pin = ir::InputPin::new_typed("b", DataType::Vec4);
        vec4_pin.connect(vec4_var).unwrap();

        let layout = UboLayout {
            size: 32,
            fields: vec![
                UboField {
                    name: "a".to_owned(),
                    offset: 0,
                    shader_type: ShaderType::Float,
                },
                UboField {
                    name: "b".to_owned(),
                    offset: 16,
                    shader_type: ShaderType::Vec4,
                },
            ],
        };
        let ubo = {
            let mut ubo = DtnUniformBuffer::new(layout);
            ubo.label = Some("ubo".to_owned());
            ubo.uniforms = vec![vec4_pin, float_pin]; // reverse of the field order
            graph.add_node(ubo)
        };
        graph.set_output(ubo);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();
        let uniform_buffer = function
            .operations
            .iter()
            .find_map(|op| {
                if let Operation::UniformBuffer(uniform_buffer) = op {
                    Some(uniform_buffer)
                } else {
                    None
                }
            })
            .expect("expected a UniformBuffer operation");

        assert_eq!(
            uniform_buffer
                .uniforms
                .iter()
                .map(|u| u.offset)
                .collect::<Vec<_>>(),
            vec![16, 0]
        );
        assert_eq!(uniform_buffer.size, 32);
    }

    /// A pin whose name matches no layout field is a compiler bug, caught at codegen.
    #[test]
    fn uniform_buffer_pin_with_no_matching_field_errors() {
        let mut graph = IrGraph::new();
        let float_var = graph.add_node(test_variable("a", DataType::Float));
        let mut pin = ir::InputPin::new_typed("typo", DataType::Float);
        pin.connect(float_var).unwrap();

        let ubo = {
            let mut ubo = DtnUniformBuffer::new(UboLayout {
                size: 4,
                fields: vec![UboField {
                    name: "a".to_owned(),
                    offset: 0,
                    shader_type: ShaderType::Float,
                }],
            });
            ubo.uniforms = vec![pin];
            graph.add_node(ubo)
        };
        graph.set_output(ubo);

        assert!(codegen(&graph).is_err());
    }

    /// A math expression reads no ambient state: each `{name}` resolves to a
    /// source-fed pin (resolved on reference), named after the pin feeding it.
    #[test]
    fn codegens_math_expression_to_source_fed_pins() {
        let mut graph = IrGraph::new();

        let width = {
            let mut width = DtnImageSizeComponent::new(ImageSizeComponent::Width);
            width.size.connect(graph.add_node(DtnRenderSize));
            let pixels = graph.add_node(width);
            let mut as_float = DtnConvertTo::<DtyFloat>::new_from(DataType::Int);
            as_float.input.connect(pixels).unwrap();
            graph.add_node(as_float)
        };
        let scale = graph.add_node(test_variable("scale", DataType::Float));

        let expression = {
            let mut expression = DtnMathExpression::new("{WIDTH} * {scale}");
            expression.label = Some("size".to_owned());
            expression
                .input_pin("WIDTH")
                .unwrap()
                .connect(width)
                .unwrap();
            expression
                .input_pin("scale")
                .unwrap()
                .connect(scale)
                .unwrap();
            graph.add_node(expression)
        };
        graph.set_output(expression);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();
        let math_expression = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::MathExpression(math_expression) => Some(math_expression),
                _ => None,
            })
            .expect("expected a MathExpression operation");

        assert_eq!(math_expression.expression, "{WIDTH} * {scale}");
        assert_eq!(math_expression.named_inputs.len(), 2);
        assert_eq!(math_expression.named_inputs[0].name_in_expression, "WIDTH");
        assert!(
            matches!(
                math_expression.named_inputs[0].pin.from,
                OutputPinRef::Operation { .. }
            ),
            "{{WIDTH}} is fed by the component extractor, not read ambiently"
        );
        assert_eq!(math_expression.named_inputs[1].name_in_expression, "scale");
        assert!(matches!(
            math_expression.named_inputs[1].pin.from,
            OutputPinRef::Source(_)
        ));
    }

    /// The render size reaches an expression as two numbers and comes back as an
    /// `ImageSize` - the chain an ISF pass size expands into.
    #[test]
    fn codegens_an_image_size_split_and_rebuilt() {
        let mut graph = IrGraph::new();

        let render_size = graph.add_node(DtnRenderSize);
        let mut component = |component| {
            let mut extract = DtnImageSizeComponent::new(component);
            extract.size.connect(render_size);
            graph.add_node(extract)
        };
        let width = component(ImageSizeComponent::Width);
        let height = component(ImageSizeComponent::Height);

        let size = {
            let mut size = DtnImageSizeFromComponents::new();
            size.width.connect(width);
            size.height.connect(height);
            graph.add_node(size)
        };
        graph.set_output(size);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();
        let components: Vec<_> = function
            .operations
            .iter()
            .filter_map(|op| match op {
                Operation::ImageSizeComponent(image_size_component) => Some(image_size_component),
                _ => None,
            })
            .collect();
        assert_eq!(components.len(), 2);
        assert!(matches!(components[0].component, ImageSizeComponent::Width));
        assert!(matches!(
            components[1].component,
            ImageSizeComponent::Height
        ));

        let from_components = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::ImageSizeFromComponents(image_size_from_components) => {
                    Some(image_size_from_components)
                }
                _ => None,
            })
            .expect("expected an ImageSizeFromComponents operation");
        assert!(matches!(
            from_components.width.from,
            OutputPinRef::Operation { .. }
        ));
        assert!(matches!(
            from_components.height.from,
            OutputPinRef::Operation { .. }
        ));
    }

    /// A `Float -> Int` conversion carries its rounding policy into the op,
    /// rather than going through the generic parameterless convert.
    #[test]
    fn codegens_float_to_uint_with_its_rounding() {
        let mut graph = IrGraph::new();

        let float = graph.add_node(test_variable("scale", DataType::Float));
        let rounded = {
            let mut rounded = DtnConvertFloatToInt::new(RoundingMode::Round);
            rounded.float.connect(float).unwrap();
            graph.add_node(rounded)
        };
        graph.set_output(rounded);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();
        let convert = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::ConvertFloatToInt(convert_float_to_int) => Some(convert_float_to_int),
                _ => None,
            })
            .expect("expected a ConvertFloatToInt operation");
        assert!(matches!(convert.rounding, RoundingMode::Round));
    }

    /// A scene called from two places is one function of the module, linked
    /// once: the module holds the entry and the scene.
    #[test]
    fn two_calls_of_one_module_link_it_once() {
        let scene = {
            let mut graph = DataGraph::new();
            let color = graph.add_node(DtnConstant::new(ColorValue {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            }));
            let size = graph.add_node(DtnRenderSize);
            let mut flat = DtnFlatColorImage::new();
            flat.color.connect(color);
            flat.size.connect(size);
            let image = graph.add_node(flat);
            graph.set_output(image);
            Arc::new(compile(Box::new(graph)).expect("the scene compiles"))
        };
        let signature = Signature {
            inputs: vec![],
            output: OutputPinSpec::new("image", DataType::Image),
        };
        let mut graph = DataGraph::new();
        let first = graph.add_node(DtnCall::new("first", &signature, scene.clone()));
        graph.add_node(DtnCall::new("second", &signature, scene));
        graph.set_output(first);
        let module = compile(Box::new(graph)).expect("the calls compile");
        assert_eq!(module.functions().count(), 2);
    }
}
