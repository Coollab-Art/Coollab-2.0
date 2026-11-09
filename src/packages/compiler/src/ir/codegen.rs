//! Generates the `Module` the runtime runs from one unit's `IrGraph`: the
//! unit's flat, executable `Function`, and the functions it calls. Each IR
//! node resolves to an `OutputPinRef` - operations append to the ordered
//! execution list, sources to the resolved-on-reference pool - and a graph
//! input becomes the function's *parameter* (`Source::GraphInput`). A **gated
//! container** (a switcher scene, a state's initial value, a `PerChannel`
//! body) holds an unexpanded node and is a separate compilation unit, a
//! function of the module it calls (`compile_unit`). An unplugged pin is a
//! codegen error. See `85-IrGraph and OpList.md` and `222-Flat Module.md`.

use super::*;
use crate::compile::{compile_unit, verify_signature};
use crate::data_graph::DynOutputNode;
#[cfg(test)]
use crate::ir;
use runtime::Placeholder;
// The generated, thin pin - not the compiler's fat `pin::InputPin` (see
// `116-Ir Prefix and Pin Type Naming.md`).
use runtime::operations::AuthoredId;
use runtime::operations::input_pin::{InputPin, UntypedInputPin};
use runtime::operations::wgpu;
use std::collections::btree_map::Entry;
use std::collections::{HashMap, HashSet};
use utils::{OptionExt, ResultExt};
use utils::{Result, internal_error, user_error};
use values::prelude::{ColorValue, Value};

/// Lower a self-contained root node (typically a `Graph`, but any node works: a
/// Switcher scene or a state's initial value is generated the same way)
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
        written_states: HashSet::new(),
        placed_calls: HashSet::new(),
    };
    let outputs = codegen.flatten_graph(root, &[])?;
    codegen.out.output = outputs.first().copied();
    codegen.verify_states_written()?;
    Ok(codegen.out)
}

struct Codegen<'a> {
    out: Function,
    /// Where the functions this unit calls go.
    builder: &'a mut ModuleBuilder,
    /// The states a `StateWrite` of the unit writes: each has one writer.
    written_states: HashSet<StateId>,
    /// The nodes that placed the unit's calls: each places one, which its
    /// callee's state is kept under.
    placed_calls: HashSet<AuthoredId>,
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
    /// Declares `state` on the function, its initial generator compiled into
    /// a function of the module - like a Switcher scene. Every node reaching
    /// a state declares it, so they must agree.
    fn declare_state(&mut self, state: &StateSpecDyn) -> Result<()> {
        let declared = match self.out.states.entry(state.id) {
            Entry::Vacant(entry) => {
                verify_signature(
                    state.initial.as_ref(),
                    &[],
                    std::slice::from_ref(&state.data_type),
                )?;
                entry.insert(StateDeclaration {
                    data_type: state.data_type.clone(),
                    history_depth: state.history_depth,
                    initial: compile_unit(state.initial.clone_box(), self.builder)?,
                });
                return Ok(());
            }
            Entry::Occupied(entry) => entry.get().clone(),
        };
        // The initial is compiled only when the cheap facts agree: its
        // function's id is what tells two initials apart.
        let agrees = declared.data_type == state.data_type
            && declared.history_depth == state.history_depth
            && compile_unit(state.initial.clone_box(), self.builder)? == declared.initial;
        // A format names its states uniquely within a function (an ISF
        // declares one per TARGET), and a scene is a function of its own.
        if !agrees {
            return Err(internal_error!(
                "two nodes declare the state {:?} differently: one holds {:?}, {} steps deep, the other {:?}, {} steps deep, or another initial value",
                state.id,
                declared.data_type,
                declared.history_depth,
                state.data_type,
                state.history_depth,
            ));
        }
        Ok(())
    }

    /// Every state the function declares is written in it: a read whose
    /// write is in another function - a body, or the graph calling it -
    /// would show its initial value forever.
    fn verify_states_written(&self) -> Result<()> {
        for id in self.out.states.keys() {
            if !self.written_states.contains(id) {
                return Err(user_error!(
                    "the state {id:?} is read but never written in the same graph: it would always show its initial value"
                )
                .fix("write the state in the graph that reads it, not in a node inside it or around it"));
            }
        }
        Ok(())
    }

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
                let bindings =
                    self.codegen_bindings(view, memo, pipeline.from, &render_pass.bindings)?;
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
                            bindings,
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
                let bindings =
                    self.codegen_bindings(view, memo, pipeline.from, &compute_pass.bindings)?;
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
                            bindings,
                            workgroup_count_x,
                            workgroup_count_y,
                            workgroup_count_z,
                        }))),
                )
            }
            IrNode::StateWrite(node) => {
                self.declare_state(&node.state)?;
                if !self.written_states.insert(node.state.id) {
                    return Err(internal_error!(
                        "the state {:?} is written twice in one graph: a state has one writer",
                        node.state.id
                    ));
                }
                let next = self.resolve_pin(view, memo, &node.next)?;
                op_ref(self.out.add_operation(Operation::StateWrite(OpStateWrite {
                    label: None,
                    id: node.state.id,
                    next: UntypedInputPin { from: next },
                })))
            }
            IrNode::StateRead(node) => {
                self.declare_state(&node.state)?;
                let steps_ago = self.resolve_pin(view, memo, &node.steps_ago)?;
                op_ref(self.out.add_operation(Operation::StateRead(OpStateRead {
                    label: None,
                    id: node.state.id,
                    steps_ago: InputPin::new(steps_ago),
                })))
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
                        extra_usage: op.extra_usage,
                        size: InputPin::new(size),
                    },
                )))
            }
            IrNode::ZeroedBuffer(op) => {
                let size_in_bytes = self.resolve_pin(view, memo, &op.size_in_bytes)?;
                op_ref(
                    self.out
                        .add_operation(Operation::ZeroedBuffer(OpZeroedBuffer {
                            label: op.label.clone(),
                            size_in_bytes: InputPin::new(size_in_bytes),
                        })),
                )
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
                        offset_in_bytes: field.offset,
                        value: UntypedInputPin { from },
                        shader_type: field.shader_type,
                    });
                }
                op_ref(
                    self.out
                        .add_operation(Operation::UniformBuffer(OpUniformBuffer {
                            label: op.label.clone(),
                            size_in_bytes: op.layout.size,
                            uniforms,
                        })),
                )
            }
            IrNode::MathExpression(op) => {
                let (segments, inputs) =
                    self.bake_template(view, memo, &op.expression, &op.named_inputs)?;
                op_ref(
                    self.out
                        .add_operation(Operation::MathExpression(OpMathExpression {
                            label: Some(op.label.clone().unwrap_or_else(|| op.expression.clone())),
                            segments,
                            inputs,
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
                let (segments, inputs) =
                    self.bake_template(view, memo, &op.template, &op.named_inputs)?;
                op_ref(
                    self.out
                        .add_operation(Operation::TextTemplate(OpTextTemplate {
                            label: Some(op.label.clone().unwrap_or_else(|| op.template.clone())),
                            segments,
                            inputs,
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
            IrNode::DefaultFont(op) => op_ref(self.out.add_operation(Operation::DefaultFont(
                OpDefaultFont {
                    label: op.label.clone(),
                },
            ))),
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
                if !is_convertible(&from, &op.to) {
                    return Err(internal_error!(
                        "no conversion from {from:?} to {:?}",
                        op.to
                    ));
                }
                let input = self.resolve_pin(view, memo, &op.input)?; // ConvertNode keeps a bare erased pin
                op_ref(self.out.add_operation(Operation::Convert(OpConvert {
                    label: None,
                    input: UntypedInputPin { from: input },
                    to: op.to.clone(),
                })))
            }
            IrNode::Switcher(switcher) if switcher.subgraphs.is_empty() => {
                // Nothing to switch between, yet the consumer is owed an
                // image: a transparent one of the render size.
                let transparent = Value::Color(ColorValue::new(0., 0., 0., 0.));
                let color = self.out.add_source(Source::Constant(transparent));
                let size = self.out.add_source(Source::RenderSize);
                op_ref(
                    self.out
                        .add_operation(Operation::FlatColorImage(OpFlatColorImage {
                            label: switcher.label.clone(),
                            color: InputPin::new(OutputPinRef::Source(color)),
                            size: InputPin::new(OutputPinRef::Source(size)),
                        })),
                )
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
                    output_bin_count: op.output_bin_count,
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
                if let Some(node) = call.placed_by
                    && !self.placed_calls.insert(node)
                {
                    return Err(internal_error!(
                        "the node {node:?} placed two calls in one function: their states would be one"
                    ));
                }
                let function = self.builder.link(call.module());
                op_ref(self.out.add_operation(Operation::Call(OpCall {
                    label: Some(call.label.clone()),
                    function,
                    arguments,
                    placed_by: call.placed_by,
                })))
            }
            IrNode::MatchOption(node) => {
                let output = [node.data_type()];
                verify_signature(node.some(), &[node.inner()?], &output)?;
                verify_signature(node.none(), &[], &output)?;
                let some = compile_unit(node.some().clone_box(), self.builder)?;
                let none = compile_unit(node.none().clone_box(), self.builder)?;
                let option = self.resolve_pin(view, memo, &node.option)?;
                op_ref(
                    self.out
                        .add_operation(Operation::MatchOption(OpMatchOption {
                            label: node.label.clone(),
                            option: UntypedInputPin { from: option },
                            some,
                            none,
                            none_warning: node.none_warning.clone(),
                            placeholder_while_pending: Placeholder::of_data_type(&node.data_type()),
                        })),
                )
            }
            IrNode::VideoPlayer(op) => {
                let time = self.resolve_pin(view, memo, &op.time)?;
                op_ref(
                    self.out
                        .add_operation(Operation::VideoPlayer(OpVideoPlayer {
                            label: op.label.clone(),
                            path: op.path.clone(),
                            time_in_seconds: InputPin::new(time),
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
                        data_type: source.data_type.clone(),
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

    /// `template`'s placeholders matched to `pins`, named after them, and the
    /// pins resolved. A malformed template is reported here, against its node.
    fn bake_template<K: PinKind>(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        template: &str,
        pins: &[crate::pin::InputPin<K>],
    ) -> Result<(Vec<Segment>, Vec<InputPin<K>>)> {
        let names: Vec<&str> = pins.iter().map(|pin| pin.name.as_str()).collect();
        let segments = bake_template(template, &names)?;
        let inputs = pins
            .iter()
            .map(|pin| Ok(InputPin::new(self.resolve_pin(view, memo, pin)?)))
            .collect::<Result<_>>()?;
        Ok((segments, inputs))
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

    /// The pass's bindings, verified to cover its pipeline's layouts exactly,
    /// kind and access included - here instead of as a wgpu validation error
    /// when the pass runs. In the order the pass lists them. See
    /// `115-Bind Groups and Layouts as IR Nodes.md`,
    /// `114-Positional Runtime Bind Groups.md` and
    /// `121-Render Pass Bind Group Indices.md`.
    fn codegen_bindings(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        pipeline: OutputPinRef,
        slots: &[BindingSlot],
    ) -> Result<Vec<Binding>> {
        // Resolve every pin up front: the layout lookups below borrow
        // `self.out`, which `resolve_pin` mutates.
        let mut resolved = Vec::with_capacity(slots.len());
        for slot in slots {
            resolved.push(self.resolve_pin(view, memo, &slot.resource)?);
        }
        let declared = self.declared_bindings(pipeline)?;
        let types = verify_bindings_cover(&declared, slots)?;
        slots
            .iter()
            .zip(resolved)
            .zip(types)
            .map(|((slot, from), ty)| {
                Ok(Binding {
                    location: slot.location,
                    resource: binding_resource(ty, slot.access, slot.resource.data_type(), from)
                        .with_context(|| format!("binding '{}'", slot.name))?,
                })
            })
            .collect()
    }

    /// Every binding the layouts `pipeline` links declare, with its type.
    fn declared_bindings(
        &self,
        pipeline: OutputPinRef,
    ) -> Result<Vec<(BindingLocation, wgpu::BindingType)>> {
        let mut declared = Vec::new();
        for (group_index, layout) in self.pipeline_layouts(pipeline)?.into_iter().enumerate() {
            let Some(layout) = layout else { continue };
            for layout_entry in self.layout_entries(layout.from)? {
                let location = BindingLocation {
                    group_index: group_index as u32,
                    binding_index: layout_entry.binding,
                };
                declared.push((location, layout_entry.ty));
            }
        }
        Ok(declared)
    }

    /// The layouts the pipeline feeding a pass links, positional (index =
    /// `@group(N)`, `None` an empty group).
    fn pipeline_layouts(
        &self,
        pipeline: OutputPinRef,
    ) -> Result<Vec<Option<InputPin<DtyBindGroupLayout>>>> {
        let OutputPinRef::Operation { op, .. } = pipeline else {
            return Err(internal_error!(
                "a pass's 'pipeline' pin must be fed by a pipeline"
            ));
        };
        match &self.out.operations[op.0] {
            Operation::RenderPipeline(pipeline) => Ok(pipeline.bind_group_layouts.clone()),
            Operation::ComputePipeline(pipeline) => Ok(pipeline.bind_group_layouts.clone()),
            _ => Err(internal_error!(
                "a pass's 'pipeline' pin must be fed by a pipeline"
            )),
        }
    }

    /// The entries of the layout a pipeline's layout pin reads.
    fn layout_entries(&self, layout: OutputPinRef) -> Result<Vec<wgpu::BindGroupLayoutEntry>> {
        let OutputPinRef::Operation { op, .. } = layout else {
            return Err(internal_error!(
                "a pipeline's layout pins must be fed by BindGroupLayouts"
            ));
        };
        let Operation::BindGroupLayout(layout_op) = &self.out.operations[op.0] else {
            return Err(internal_error!(
                "a pipeline's layout pins must be fed by BindGroupLayouts"
            ));
        };
        Ok(layout_op.layout.entries.clone())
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
}

/// Errs unless `slots` bind every `declared` location exactly once and
/// nothing else; returns the type declared at each slot's location, in the
/// slots' order.
fn verify_bindings_cover<'a>(
    declared: &'a [(BindingLocation, wgpu::BindingType)],
    slots: &[BindingSlot],
) -> Result<Vec<&'a wgpu::BindingType>> {
    let mut types = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        let BindingLocation {
            group_index,
            binding_index,
        } = slot.location;
        if slots[..index]
            .iter()
            .any(|earlier| earlier.location == slot.location)
        {
            return Err(internal_error!(
                "the pass binds '{}' at group {group_index}, binding {binding_index}, which it already binds",
                slot.name
            ));
        }
        let Some((_, ty)) = declared
            .iter()
            .find(|(location, _)| *location == slot.location)
        else {
            return Err(internal_error!(
                "the pass binds '{}' at group {group_index}, binding {binding_index}, where its pipeline's layouts declare no binding",
                slot.name
            ));
        };
        types.push(ty);
    }
    if let Some((location, _)) = declared
        .iter()
        .find(|(location, _)| !slots.iter().any(|slot| slot.location == *location))
    {
        return Err(internal_error!(
            "the pipeline's layout declares group {}, binding {}, but the pass binds nothing there",
            location.group_index,
            location.binding_index
        ));
    }
    Ok(types)
}

/// The `BindingResource` for a producer of `data_type` bound at a layout
/// entry of type `ty`. Errs when the kinds or the access disagree.
fn binding_resource(
    ty: &wgpu::BindingType,
    access: BindingAccess,
    data_type: DataType,
    from: OutputPinRef,
) -> Result<BindingResource> {
    let declared_access = BindingAccess::of(ty);
    if access.is_write() != declared_access.is_write() {
        return Err(internal_error!(
            "the pass binds it as {access:?}, but the shader declares it {declared_access:?}"
        ));
    }
    Ok(match (ty, data_type) {
        (
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                ..
            },
            DataType::UniformBuffer,
        ) => BindingResource::UniformBuffer(InputPin::new(from)),
        (
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { .. },
                ..
            },
            DataType::StorageBuffer,
        ) => {
            if access == BindingAccess::Write(WriteMode::Overwrite) {
                return Err(internal_error!(
                    "a storage buffer cannot be overwritten: WGSL has no write-only storage buffer, so its content may be read"
                ));
            }
            BindingResource::StorageBuffer {
                buffer: InputPin::new(from),
                access,
            }
        }
        (
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                ..
            },
            DataType::Depth,
        ) => BindingResource::DepthTexture(InputPin::new(from)),
        // Any non-depth texture binding takes a color `Image` producer; the
        // guard keeps a color image out of a depth binding (and the arm above
        // keeps depth out of a color binding). See `127-Depth Texture Type.md`.
        (wgpu::BindingType::Texture { sample_type, .. }, DataType::Image)
            if *sample_type != wgpu::TextureSampleType::Depth =>
        {
            BindingResource::Texture(InputPin::new(from))
        }
        (wgpu::BindingType::StorageTexture { format, .. }, DataType::Image) => {
            BindingResource::StorageTexture {
                image: InputPin::new(from),
                format: *format,
                access,
            }
        }
        (wgpu::BindingType::Sampler(_), DataType::Sampler) => {
            BindingResource::Sampler(InputPin::new(from))
        }
        (ty, data_type) => {
            return Err(internal_error!(
                "kind mismatch: the layout wants {ty:?}, got a {data_type:?} producer"
            ));
        }
    })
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
        | IrNode::StateRead(_)
        | IrNode::StateWrite(_)
        | IrNode::ShaderModule(_)
        | IrNode::BindGroupLayout(_)
        | IrNode::Sampler(_)
        | IrNode::RenderPipeline(_)
        | IrNode::FlatColorImage(_)
        | IrNode::UninitializedDepth(_)
        | IrNode::UninitializedImage(_)
        | IrNode::ZeroedBuffer(_)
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
        | IrNode::DefaultFont(_)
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
        | IrNode::MatchOption(_)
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
    use crate::image::flat_color_initial;
    use std::num::NonZeroUsize;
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
        let pass = add_render_pass(&mut graph, vec![image.clone()]);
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

    /// An empty switcher's transparent image is keyed by the render size, as
    /// every op reading it: read ambiently, a resize kept serving the old size.
    #[test]
    fn an_empty_switcher_reads_the_render_size_through_a_pin() {
        let mut graph = DataGraph::new();
        let switcher = switcher_in(&mut graph);
        let switcher = graph.add_node(switcher);
        graph.set_output(switcher);

        let module = compile(Box::new(graph)).unwrap();
        let function = module.entry_function();
        let output = function.output.unwrap();
        let OutputPinRef::Operation { op, .. } = output else {
            panic!("the output is an op's");
        };
        let reads_render_size =
            function.operations[op.0]
                .inputs()
                .iter()
                .any(|input| match input {
                    OutputPinRef::Source(source) => {
                        matches!(function.sources[source.0], Source::RenderSize)
                    }
                    OutputPinRef::Operation { .. } => false,
                });
        assert!(reads_render_size);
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

    /// A generator unit (no parameters, one Image out) - what an image
    /// state's initial value needs.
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

    /// An image state, 2 steps deep, transparent until written.
    fn image_state(id: StateId) -> StateSpec<DtyImage> {
        StateSpec::new(id, NonZeroUsize::new(2).unwrap(), transparent_generator())
    }

    /// A `StateWrite` of a produced image and a `StateRead` serving it back
    /// both codegen to operations naming one state, which the function
    /// declares once; its initial generator is a function of its own.
    #[test]
    fn codegens_a_state_read_and_write() {
        let mut graph = IrGraph::new();
        let state = image_state(StateId(0));

        let read = {
            let mut read = DtnStateRead::new(&state);
            read.steps_ago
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

        let mut write = DtnStateWrite::new(&state);
        write.next.connect(produced);
        graph.add_node(write); // a sink; force-resolved as an operation

        graph.set_output(read);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let state_write = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::StateWrite(state_write) => Some(state_write),
                _ => None,
            })
            .expect("expected a StateWrite operation");
        let state_read = function
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::StateRead(state_read) => Some(state_read),
                _ => None,
            })
            .expect("expected a StateRead operation");
        assert_eq!(state_write.id, state_read.id);
        let declaration = function.state(state_read.id).unwrap();
        assert_eq!(declaration.data_type, DataType::Image);
        assert_eq!(declaration.history_depth.get(), 2);
        let initial = module.function(declaration.initial).unwrap();
        assert!(
            initial
                .operations
                .iter()
                .any(|op| matches!(op, Operation::FlatColorImage(_)))
        );
    }

    /// Two states named distinctly stay distinct after a subgraph is inlined
    /// into its parent (both run in one call, with one state store). Ids are
    /// derived from what the state *is*, so nesting can't collide them and
    /// nothing has to offset them per inline.
    #[test]
    fn state_ids_stay_distinct_across_a_nested_data_graph() {
        // Inner generator: owns a state and writes to it.
        let inner_state = image_state(StateId::named("inner"));
        let mut inner = DataGraph::new();
        let inner_read = {
            let mut inner_read = DtnStateRead::new(&inner_state);
            inner_read
                .steps_ago
                .connect(inner.add_node(DtnConstant::new(IntValue(1))));
            inner.add_node(inner_read)
        };
        let mut inner_write = DtnStateWrite::new(&inner_state);
        inner_write.next.connect(inner_read);
        inner.add_node(inner_write);
        inner.set_output(inner_read);

        // Parent: its own state, and it inlines `inner`.
        let parent_state = image_state(StateId::named("parent"));
        assert_ne!(inner_state.id, parent_state.id);
        let mut parent = IrGraph::new();
        let parent_read = {
            let mut parent_read = DtnStateRead::new(&parent_state);
            parent_read
                .steps_ago
                .connect(parent.add_node(DtnConstant::new(IntValue(1))));
            parent.add_node(parent_read)
        };
        let mut parent_write = DtnStateWrite::new(&parent_state);
        parent_write.next.connect(parent_read);
        parent.add_node(parent_write);
        let subgraph = parent.add_node(inner).unwrap();
        parent.set_output(subgraph.output_pin().unwrap());

        let module = codegen(&parent).unwrap();
        assert_eq!(module.entry_function().states.len(), 2);
    }

    /// Each node reaching a state declares it; two disagreeing - here on its
    /// depth - would leave the depth to whichever codegen met first.
    #[test]
    fn two_nodes_declaring_one_state_differently_are_refused() {
        let mut graph = IrGraph::new();
        let read = {
            let mut read = DtnStateRead::new(&StateSpec::<DtyImage>::new(
                StateId(0),
                NonZeroUsize::MIN,
                transparent_generator(),
            ));
            read.steps_ago
                .connect(graph.add_node(DtnConstant::new(IntValue(1))));
            graph.add_node(read)
        };
        let mut write = DtnStateWrite::new(&image_state(StateId(0)));
        write.next.connect(read);
        graph.add_node(write);
        graph.set_output(read);
        assert!(codegen(&graph).is_err());
    }

    /// Two writers of one state in one step would each overwrite the other.
    #[test]
    fn a_state_written_twice_is_refused() {
        let mut graph = IrGraph::new();
        let state = image_state(StateId(0));
        let read = {
            let mut read = DtnStateRead::new(&state);
            read.steps_ago
                .connect(graph.add_node(DtnConstant::new(IntValue(1))));
            graph.add_node(read)
        };
        for _ in 0..2 {
            let mut write = DtnStateWrite::new(&state);
            write.next.connect(read);
            graph.add_node(write);
        }
        graph.set_output(read);
        assert!(codegen(&graph).is_err());
    }

    /// Two nodes of one state agreeing on everything but their initial
    /// values are refused too.
    #[test]
    fn two_nodes_declaring_one_state_with_two_initials_are_refused() {
        let mut graph = IrGraph::new();
        let read = {
            let mut read = DtnStateRead::new(&StateSpec::<DtyImage>::new(
                StateId(0),
                NonZeroUsize::new(2).unwrap(),
                flat_color_initial(ColorValue::new(1., 0., 0., 1.)),
            ));
            read.steps_ago
                .connect(graph.add_node(DtnConstant::new(IntValue(1))));
            graph.add_node(read)
        };
        let mut write = DtnStateWrite::new(&image_state(StateId(0)));
        write.next.connect(read);
        graph.add_node(write);
        graph.set_output(read);
        assert!(codegen(&graph).is_err());
    }

    /// A state read with no write in its graph - as when the write is in the
    /// graph around the body reading it - would show its initial value
    /// forever.
    #[test]
    fn a_state_read_but_not_written_in_its_graph_is_refused() {
        let mut graph = IrGraph::new();
        let state = image_state(StateId(0));
        let read = {
            let mut read = DtnStateRead::new(&state);
            read.steps_ago
                .connect(graph.add_node(DtnConstant::new(IntValue(1))));
            graph.add_node(read)
        };
        graph.set_output(read);
        assert!(codegen(&graph).is_err());
    }

    /// Constant sources fold into the pool, and the operation references them.
    #[test]
    fn codegens_a_constant_fed_load_file() {
        let mut graph = IrGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new("a.png")));
        let file = {
            let mut load_file = DtnLoadFile::new();
            load_file.label = Some("load".to_owned());
            load_file.path.connect(path);
            graph.add_node(load_file)
        };
        graph.set_output(file);

        let module = codegen(&graph).unwrap();
        let function = module.entry_function();

        let load_op = op_index_where(function, |op| matches!(op, Operation::LoadFile(_)));
        assert_eq!(
            function.sources.len(),
            1,
            "the path constant folded into the pool"
        );
        let Operation::LoadFile(load) = &function.operations[load_op] else {
            unreachable!()
        };
        assert_eq!(load.path.from, OutputPinRef::Source(SourceIndex(0)));
    }

    /// Each case of a match is checked against what it is called with: the
    /// read bytes for the decode, nothing for the image standing in, which
    /// says no file is picked.
    #[test]
    fn a_load_image_codegens_both_its_cases_and_warns_with_no_file() {
        let mut graph = DataGraph::new();
        let image = {
            let mut image = crate::image::DtnLoadImage::new();
            image
                .path
                .connect(graph.add_node(DtnConstant::new(PathValue::new("a.png"))));
            graph.add_node(image)
        };
        graph.set_output(image);
        let module = compile(Box::new(graph)).unwrap();
        assert!(module.entry_function().operations.iter().any(|op| matches!(
            op,
            Operation::MatchOption(match_option) if match_option.none_warning.is_some()
        )));
    }

    /// A case returning another type than the match is refused at codegen,
    /// not when the case runs.
    #[test]
    fn a_match_whose_case_returns_another_type_is_an_error() {
        let mut graph = IrGraph::new();
        let file = {
            let mut file = DtnLoadFile::new();
            file.path
                .connect(graph.add_node(DtnConstant::new(PathValue::new("a.png"))));
            graph.add_node(file)
        };
        let decoded = DataGraph::of_one_input::<DtyBytes, _>("bytes", |graph, bytes| {
            let mut decode = DtnDecodeImage::new();
            decode.data.connect(bytes);
            graph.add_node(decode)
        });
        let mut match_option = DtnMatchOption::new::<DtyBytes, DtyImage>(
            Box::new(decoded),
            Box::new(DtnDefaultFont::new()),
        );
        match_option.option.connect(file).unwrap();
        let image = graph.add_node(match_option);
        graph.set_output(image);
        assert!(codegen(&graph).is_err());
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
    /// bind at a UBO binding.
    fn empty_ubo(graph: &mut IrGraph) -> OutputPin<DtyUniformBuffer> {
        graph.add_node(DtnUniformBuffer::new(UboLayout {
            size: 16,
            fields: vec![],
        }))
    }

    /// A `FlatColorImage` producer to bind at a texture binding.
    fn flat_color(graph: &mut IrGraph) -> OutputPin<DtyImage> {
        let color = graph.add_node(DtnConstant::new(ColorValue::new(1., 0., 0., 1.)));
        let mut flat = DtnFlatColorImage::new();
        flat.color.connect(color);
        flat.size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(flat)
    }

    /// A render pass whose pipeline links one layout per `(group, entries)`
    /// pair, with `bind` adding its bindings - the pass's codegen result.
    fn codegen_pass_over_layouts(
        layouts: &[(u32, Vec<wgpu::BindGroupLayoutEntry>)],
        bind: impl FnOnce(&mut IrGraph, &mut DtnRenderPass),
    ) -> Result<Module> {
        use runtime::operations::prelude::ShaderStage;

        let mut graph = IrGraph::new();
        let vertex = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
            for (group_index, entries) in layouts {
                let layout = graph.add_node(DtnBindGroupLayout {
                    label: None,
                    layout: BindGroupLayoutDesc {
                        entries: entries.clone(),
                    },
                });
                pipeline.add_bind_group_layout(*group_index, layout);
            }
            pipeline.vertex_shader.connect(vertex);
            pipeline.fragment_shader.connect(fragment);
            graph.add_node(pipeline)
        };
        let mut render_pass = DtnRenderPass::new();
        bind(&mut graph, &mut render_pass);
        render_pass.pipeline.connect(pipeline);
        render_pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
        attach_color_attachment(&mut graph, &mut render_pass);
        let pass = graph.add_node(render_pass);
        graph.set_output(pass.output_pin().unwrap());
        codegen(&graph)
    }

    fn location(group_index: u32, binding_index: u32) -> BindingLocation {
        BindingLocation {
            group_index,
            binding_index,
        }
    }

    fn render_pass_op(module: &Module) -> &OpRenderPass {
        module
            .entry_function()
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::RenderPass(render_pass) => Some(&**render_pass),
                _ => None,
            })
            .expect("expected a RenderPass operation")
    }

    /// The pass's bindings come out in the order it lists them - the order of
    /// a compute pass's outputs - with their binding numbers, each resolved to
    /// the right resource kind.
    #[test]
    fn codegens_bindings_in_the_pass_order() {
        let module = codegen_pass_over_layouts(
            &[(
                0,
                vec![
                    ubo_layout_entry(0),
                    texture_layout_entry(1, wgpu::TextureSampleType::Float { filterable: true }),
                ],
            )],
            |graph, render_pass| {
                let texture = flat_color(graph);
                let ubo = empty_ubo(graph);
                render_pass.add_binding("tex", location(0, 1), texture);
                render_pass.add_binding("ubo", location(0, 0), ubo);
            },
        )
        .unwrap();
        assert!(matches!(
            &render_pass_op(&module).bindings[..],
            [
                Binding {
                    location: BindingLocation {
                        group_index: 0,
                        binding_index: 1,
                    },
                    resource: BindingResource::Texture(_),
                },
                Binding {
                    location: BindingLocation {
                        group_index: 0,
                        binding_index: 0,
                    },
                    resource: BindingResource::UniformBuffer(_),
                },
            ]
        ));
    }

    fn storage_texture_layout_entry(
        access: wgpu::StorageTextureAccess,
    ) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        }
    }

    /// Whether a binding is written is the shader's to say: a pass reading a
    /// storage texture the shader writes fails at codegen, and so does a pass
    /// writing one the shader only reads.
    #[test]
    fn a_binding_whose_access_mismatches_its_layout_errors() {
        let read = |access| {
            codegen_pass_over_layouts(
                &[(0, vec![storage_texture_layout_entry(access)])],
                |graph, render_pass| {
                    let image = flat_color(graph);
                    render_pass.add_binding("image", location(0, 0), image);
                },
            )
        };
        assert!(read(wgpu::StorageTextureAccess::ReadOnly).is_ok());
        assert!(read(wgpu::StorageTextureAccess::WriteOnly).is_err());
        assert!(read(wgpu::StorageTextureAccess::ReadWrite).is_err());

        let written = |access| {
            let mut graph = IrGraph::new();
            let layout = graph.add_node(DtnBindGroupLayout {
                label: None,
                layout: BindGroupLayoutDesc {
                    entries: vec![storage_texture_layout_entry(access)],
                },
            });
            let pipeline = {
                let mut pipeline = DtnComputePipeline::new();
                pipeline.compute_shader.connect(
                    graph.add_node(DtnShaderModule::wgsl("// wgsl", ShaderStage::Compute)),
                );
                pipeline.add_bind_group_layout(0, layout);
                graph.add_node(pipeline)
            };
            let image = add_uninitialized_image(&mut graph);
            let compute_pass = {
                let mut pass = DtnComputePass::new();
                pass.pipeline.connect(pipeline);
                pass.workgroup_count_x
                    .connect(graph.add_node(DtnConstant::new(IntValue(1))));
                pass.add_written_binding("image", location(0, 0), WriteMode::Update, image);
                graph.add_node(pass)
            };
            graph.set_output(compute_pass.output_pin().unwrap());
            codegen(&graph)
        };
        assert!(written(wgpu::StorageTextureAccess::WriteOnly).is_ok());
        assert!(written(wgpu::StorageTextureAccess::ReadOnly).is_err());
    }

    /// Codegen asserts the bindings cover the layouts the pipeline links
    /// exactly - every declared binding once, nothing where no layout declares
    /// one - so a wrong location fails at codegen instead of as a wgpu
    /// validation error when the pass runs. The order bindings are added in is
    /// irrelevant.
    #[test]
    fn bindings_mismatching_the_pipeline_layouts_error() {
        let build = |locations: &[BindingLocation]| {
            codegen_pass_over_layouts(
                &[
                    (0, vec![ubo_layout_entry(0)]),
                    (1, vec![ubo_layout_entry(0)]),
                ],
                |graph, render_pass| {
                    let ubo = empty_ubo(graph);
                    for (index, location) in locations.iter().enumerate() {
                        render_pass.add_binding(format!("ubo{index}"), *location, ubo);
                    }
                },
            )
        };
        assert!(build(&[location(0, 0), location(1, 0)]).is_ok());
        assert!(build(&[location(1, 0), location(0, 0)]).is_ok()); // order is irrelevant
        assert!(build(&[location(0, 0)]).is_err()); // group 1 left unbound
        assert!(build(&[location(0, 0), location(1, 0), location(1, 0)]).is_err()); // bound twice
        assert!(build(&[location(0, 0), location(1, 0), location(0, 1)]).is_err()); // undeclared binding
        assert!(build(&[location(0, 0), location(1, 0), location(2, 0)]).is_err()); // out of range
    }

    /// An empty group is a `None` hole in the pipeline's layout slots: the
    /// pass binds nothing there (and may not), and the groups past the hole
    /// keep their indices.
    #[test]
    fn bindings_skip_an_empty_group_hole() {
        let build = |bind_at_hole: bool| {
            codegen_pass_over_layouts(
                &[
                    (0, vec![ubo_layout_entry(0)]),
                    (2, vec![ubo_layout_entry(0)]),
                ],
                |graph, render_pass| {
                    let ubo = empty_ubo(graph);
                    render_pass.add_binding("ubo0", location(0, 0), ubo);
                    render_pass.add_binding("ubo2", location(2, 0), ubo);
                    if bind_at_hole {
                        render_pass.add_binding("ubo1", location(1, 0), ubo);
                    }
                },
            )
        };
        let module = build(false).unwrap();
        let group_indices: Vec<u32> = render_pass_op(&module)
            .bindings
            .iter()
            .map(|binding| binding.location.group_index)
            .collect();
        assert_eq!(group_indices, vec![0, 2]);

        assert!(build(true).is_err());
    }

    #[test]
    fn binding_kind_mismatch_errors() {
        let result = codegen_pass_over_layouts(
            &[(
                0,
                vec![texture_layout_entry(
                    0,
                    wgpu::TextureSampleType::Float { filterable: true },
                )],
            )],
            |graph, render_pass| {
                let ubo = empty_ubo(graph);
                render_pass.add_binding("tex", location(0, 0), ubo);
            },
        );
        assert!(result.is_err());
    }

    /// The depth/color texture split survives to the op: a color image in a
    /// `texture_depth_2d` binding (and depth in a filterable-float one) errors,
    /// and a matched pair codegens to the matching resource variants.
    /// See `127-Depth Texture Type.md`.
    #[test]
    fn binding_depth_vs_color_texture_kind_is_checked() {
        enum Producer {
            Color,
            Depth,
        }
        let build = |sample_type: wgpu::TextureSampleType, producer: Producer| {
            codegen_pass_over_layouts(
                &[(0, vec![texture_layout_entry(0, sample_type)])],
                |graph, render_pass| match producer {
                    Producer::Color => {
                        let image = flat_color(graph);
                        render_pass.add_binding("tex", location(0, 0), image);
                    }
                    Producer::Depth => {
                        let mut depth =
                            DtnUninitializedDepth::new(wgpu::TextureFormat::Depth32Float);
                        depth.size.connect(graph.add_node(DtnRenderSize));
                        let depth = graph.add_node(depth);
                        render_pass.add_binding("tex", location(0, 0), depth);
                    }
                },
            )
        };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let depth = wgpu::TextureSampleType::Depth;
        assert!(build(float, Producer::Color).is_ok());
        assert!(build(depth, Producer::Depth).is_ok());
        assert!(build(depth, Producer::Color).is_err());
        assert!(build(float, Producer::Depth).is_err());

        // The matched pairs land on distinct resource variants.
        let module = build(depth, Producer::Depth).unwrap();
        assert!(matches!(
            render_pass_op(&module).bindings[0].resource,
            BindingResource::DepthTexture(_)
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
                .map(|uniform| uniform.offset_in_bytes)
                .collect::<Vec<_>>(),
            vec![16, 0]
        );
        assert_eq!(uniform_buffer.size_in_bytes, 32);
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

        assert_eq!(
            math_expression.segments,
            vec![
                Segment::Input(0),
                Segment::Literal(" * ".to_owned()),
                Segment::Input(1),
            ]
        );
        assert!(
            matches!(
                math_expression.inputs[0].from,
                OutputPinRef::Operation { .. }
            ),
            "{{WIDTH}} is fed by the component extractor, not read ambiently"
        );
        assert!(matches!(
            math_expression.inputs[1].from,
            OutputPinRef::Source(_)
        ));
    }

    /// A malformed template derives no pins, so nothing complains before
    /// codegen bakes it.
    #[test]
    fn a_malformed_template_fails_codegen() {
        let mut graph = IrGraph::new();
        let template = graph.add_node(DtnTextTemplate::new("{width"));
        graph.set_output(template);
        assert!(codegen(&graph).is_err());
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

    /// A scene of a red image, compiled on its own, and its signature.
    fn red_scene() -> (Arc<Module>, Signature) {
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
        let scene = Arc::new(compile(Box::new(graph)).expect("the scene compiles"));
        let signature = Signature {
            inputs: vec![],
            output: OutputPinSpec::new("image", DataType::Image),
        };
        (scene, signature)
    }

    /// A scene called from two places is one function of the module, linked
    /// once: the module holds the entry and the scene.
    #[test]
    fn two_calls_of_one_module_link_it_once() {
        let (scene, signature) = red_scene();
        let mut graph = DataGraph::new();
        let first = graph.add_node(DtnCall::new("first", &signature, scene.clone()));
        graph.add_node(DtnCall::new("second", &signature, scene));
        graph.set_output(first);
        let module = compile(Box::new(graph)).expect("the calls compile");
        assert_eq!(module.functions().count(), 2);
    }

    /// Two calls placed by one node would keep one state between them.
    #[test]
    fn two_calls_placed_by_one_node_are_refused() {
        let (scene, signature) = red_scene();
        let placed_by_one_node = |label: &str, scene: Arc<Module>| {
            let mut call = DtnCall::new(label, &signature, scene);
            call.placed_by = Some(AuthoredId(1));
            call
        };
        let mut graph = DataGraph::new();
        let first = graph.add_node(placed_by_one_node("first", scene.clone()));
        graph.add_node(placed_by_one_node("second", scene));
        graph.set_output(first);
        assert!(compile(Box::new(graph)).is_err());
    }
}
