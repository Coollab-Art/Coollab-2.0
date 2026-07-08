//! Lowers a root `IrNode` (IR) to the flat, executable `OpSequenceDesc`. Each IR
//! node resolves to an `OutputPinRef` - operations append to the ordered
//! execution list, sources to the resolved-on-reference pool - and **subgraphs
//! are inlined** (their inner nodes spliced into the parent, `GraphInput`s
//! redirected to the producers the parent wired to them). A `Graph` root inlines
//! like any other node. An unplugged pin is a lowering error. See
//! `85-IrGraph and OpList.md`.

use super::*;
use std::collections::HashMap;
use utils::Result;

/// Lower a self-contained root node (typically a `Graph`, but any node works: a
/// Switcher scene or a FrameHistoryRead fallback is lowered the same way). The
/// node has no parent inputs; its primary output is the sequence output. See
/// `107-Ir Holds a Node.md`.
pub fn lower(root: &IrNode) -> Result<OpSequenceDesc> {
    let mut lowering = Lowering::default();
    let output = lowering.flatten(std::slice::from_ref(root), IrPinRef::new(NodeIndex(0)), &[])?;
    lowering.out.output = Some(output);
    Ok(lowering.out)
}

#[derive(Default)]
struct Lowering {
    out: OpSequenceDesc,
}

/// Immutable view of the node list currently being flattened.
struct GraphView<'a> {
    nodes: &'a [IrNode],
    /// `OutputPinRef` feeding each `GraphInput` slot (the parent's producers).
    input_refs: &'a [OutputPinRef],
}

/// IR `NodeIndex` -> lowered base `OutputPinRef` (operation output 0, source
/// ref, or an inlined subgraph's inner output), per graph instance.
#[derive(Default)]
struct Memo {
    nodes: HashMap<NodeIndex, OutputPinRef>,
}

impl Lowering {
    /// Flatten `nodes` into the shared `out`, returning the `OutputPinRef` of the
    /// requested `output` pin. `input_refs` supplies a producer per `GraphInput`
    /// slot.
    fn flatten(
        &mut self,
        nodes: &[IrNode],
        output: IrPinRef,
        input_refs: &[OutputPinRef],
    ) -> Result<OutputPinRef> {
        let view = GraphView { nodes, input_refs };
        let mut memo = Memo::default();

        // Force-resolve every operation node (preserves side-effecting / unreferenced
        // ones), in node order; sources are added lazily when first referenced.
        for (i, node) in nodes.iter().enumerate() {
            if is_operation(node) {
                self.resolve_node(&view, &mut memo, NodeIndex(i))?;
            }
        }
        self.resolve_pin_ref(&view, &mut memo, output)
    }

    /// Flatten a whole graph, using its first named output as the primary. (The
    /// runtime sequence has a single output today; multiple graph outputs are a
    /// deferred consumer.)
    fn flatten_graph(
        &mut self,
        graph: &IrnGraph,
        input_refs: &[OutputPinRef],
    ) -> Result<OutputPinRef> {
        let output = graph
            .output()
            .ok_or_else(|| "graph has no output".to_string())?;
        self.flatten(&graph.nodes, output, input_refs)
    }

    /// Resolve an IR pin reference (node + output index) to its lowered producer.
    fn resolve_pin_ref(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        pin: IrPinRef,
    ) -> Result<OutputPinRef> {
        let base = self.resolve_node(view, memo, pin.node)?;
        // Carry the requested output index through (operations are single-output
        // today; a source / inlined-subgraph output ignores it).
        Ok(match base {
            OutputPinRef::Operation { op, .. } => OutputPinRef::Operation {
                op,
                output: pin.output,
            },
            other => other,
        })
    }

    /// Resolve a node (by index) to its lowered base `OutputPinRef`: append the
    /// lowered operation (or inline a subgraph), or add the source to the pool.
    /// This is where lowering hardcodes what to do with each kind of node, and
    /// where the operation/source distinction is (re)introduced - the IR has
    /// none. See `91-IrNode Unification.md`. Memoized per graph instance.
    fn resolve_node(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        index: NodeIndex,
    ) -> Result<OutputPinRef> {
        if let Some(reference) = memo.nodes.get(&index) {
            return Ok(*reference);
        }
        let reference = match &view.nodes[index.0] {
            // --- Operations: appended to the ordered execution list ---
            IrNode::RenderPass(render_pass) => {
                let desc = self.lower_render_pass(view, memo, render_pass)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::RenderPass(Box::new(desc))),
                )
            }
            IrNode::FrameHistoryWrite(node) => {
                let image = self.resolve_pin(view, memo, &node.input_pins.image)?;
                op_ref(self.out.add_operation(OperationDesc::FrameHistoryWrite(
                    OpFrameHistoryWriteDesc {
                        history_id: node.history_id,
                        max_frames_ago: node.max_frames_ago,
                        image: InputPin::new(image),
                    },
                )))
            }
            IrNode::FrameHistoryRead(node) => {
                let frames_ago = self.resolve_pin(view, memo, &node.input_pins.frames_ago)?;
                // The fallback is a generator (no parent inputs), lowered as its own
                // self-contained sequence - like a Switcher scene.
                let fallback = lower(&node.fallback)?;
                op_ref(self.out.add_operation(OperationDesc::FrameHistoryRead(
                    OpFrameHistoryReadDesc {
                        history_id: node.history_id,
                        frames_ago: InputPin::new(frames_ago),
                        fallback,
                    },
                )))
            }
            IrNode::ShaderModule(node) => op_ref(self.out.add_operation(
                OperationDesc::ShaderModule(OpShaderModuleDesc {
                    label: node.label.clone(),
                    code: node.code.clone(),
                    language: node.language,
                    stage: node.stage,
                    entry_point: node.entry_point.clone(),
                }),
            )),
            IrNode::RenderPipeline(node) => {
                let vertex_shader = self.resolve_pin(view, memo, &node.input_pins.vertex_shader)?;
                let fragment_shader =
                    self.resolve_pin(view, memo, &node.input_pins.fragment_shader)?;
                
                let mut vertex_buffer_layouts = Vec::with_capacity(node.vertex_buffer_layouts.len());
                for pin in &node.vertex_buffer_layouts {
                    let from = pin.from.ok_or_else(|| "unplugged vertex buffer layout pin".to_string())?;
                    let layout_node = &view.nodes[from.node.0];
                    if let IrNode::VertexBufferLayout(vbl) = layout_node {
                        vertex_buffer_layouts.push(VertexBufferLayoutDesc {
                            array_stride: vbl.array_stride,
                            step_mode: vbl.step_mode,
                            attributes: vbl.attributes.clone(),
                        });
                    } else {
                        return Err("expected VertexBufferLayout node".into());
                    }
                }

                op_ref(self.out.add_operation(OperationDesc::RenderPipeline(
                    OpRenderPipelineDesc {
                        label: node.label.clone(),
                        vertex_shader: InputPin::new(vertex_shader),
                        fragment_shader: InputPin::new(fragment_shader),
                        output_format: node.output_format,
                        depth_format: node.depth_format,
                        bind_group_layouts: node.bind_group_layouts.clone(),
                        vertex_buffer_layouts,
                    },
                )))
            }
            IrNode::FlatColor(op) => {
                let color = self.resolve_pin(view, memo, &op.input_pins.color)?;
                let size = self.resolve_pin(view, memo, &op.input_pins.size)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::FlatColor(OpFlatColorDesc {
                            label: op.label.clone(),
                            color: InputPin::new(color),
                            size: InputPin::new(size),
                        })),
                )
            }
            IrNode::InitDepth(op) => {
                let size = self.resolve_pin(view, memo, &op.input_pins.size)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::InitDepth(OpInitDepthDesc {
                            label: op.label.clone(),
                            format: op.format,
                            size: InputPin::new(size),
                        })),
                )
            }
            IrNode::LoadImage(op) => {
                let path = self.resolve_pin(view, memo, &op.input_pins.path)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::LoadImage(OpLoadImageDesc {
                            label: op.label.clone(),
                            path: InputPin::new(path),
                            is_hot_reloaded: op.is_hot_reloaded,
                        })),
                )
            }
            IrNode::VertexBuffer(op) => op_ref(self.out.add_operation(
                OperationDesc::VertexBuffer(OpVertexBufferDesc {
                    label: op.label.clone(),
                    data: op.data.clone(),
                }),
            )),
            IrNode::IndexBuffer(op) => op_ref(self.out.add_operation(OperationDesc::IndexBuffer(
                OpIndexBufferDesc {
                    label: op.label.clone(),
                    data: op.data.clone(),
                },
            ))),
            IrNode::UniformBuffer(op) => {
                let field_types: Vec<DataType> =
                    op.uniforms.iter().map(|pin| pin.data_type()).collect();
                let layout = ubo_layout::ubo_layout(&field_types)?;
                let mut uniforms = Vec::with_capacity(op.uniforms.len());
                for (pin, offset) in op.uniforms.iter().zip(layout.offsets) {
                    let from = self.resolve_pin(view, memo, pin)?;
                    uniforms.push(UniformDesc { offset, from });
                }
                op_ref(
                    self.out
                        .add_operation(OperationDesc::UniformBuffer(OpUniformBufferDesc {
                            label: op.label.clone(),
                            size: layout.size,
                            uniforms,
                        })),
                )
            }
            IrNode::RenderSizeExpression(op) => {
                let render_size = self.lower_render_size(view, memo, &op.render_size)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::RenderSize(OpRenderSizeDesc {
                            label: op.label.clone(),
                            render_size,
                        })),
                )
            }
            IrNode::ResizeImage(op) => {
                let image = self.resolve_pin(view, memo, &op.input_pins.image)?;
                let placement = self.resolve_pin(view, memo, &op.input_pins.placement)?;
                let filter = self.resolve_pin(view, memo, &op.input_pins.filter)?;
                let target_size = self.resolve_pin(view, memo, &op.input_pins.target_size)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::ResizeImage(OpResizeImageDesc {
                            label: op.label.clone(),
                            image: InputPin::new(image),
                            target_size: InputPin::new(target_size),
                            behaviour: ResizeBehaviourDesc {
                                placement: InputPin::new(placement),
                                filter: InputPin::new(filter),
                            },
                        })),
                )
            }
            IrNode::Convert(op) => {
                let from = op.input.data_type();
                if !is_convertible(from, op.to) {
                    return Err(format!("no conversion from {from:?} to {:?}", op.to).into());
                }
                let input = self.resolve_pin(view, memo, &op.input)?; // ConvertNode keeps a bare erased pin
                op_ref(
                    self.out
                        .add_operation(OperationDesc::Convert(OpConvertDesc {
                            label: None,
                            input,
                            to: op.to,
                        })),
                )
            }
            IrNode::Switcher(switcher) => {
                // Scenes are generators (no parent inputs); each is its own sequence.
                let scenes = switcher
                    .subgraphs
                    .iter()
                    .map(lower)
                    .collect::<Result<Vec<_>>>()?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::Switcher(OpSwitcherDesc {
                            label: switcher.label.clone(),
                            scenes,
                            active_subgraph_variable_id: switcher
                                .active_subgraph_variable_id
                                .clone(),
                            variables_per_subgraph: switcher.variables_per_subgraph.clone(),
                            reset_time_on_scene_change_variable_id: switcher
                                .reset_time_on_scene_change_variable_id
                                .clone(),
                        })),
                )
            }
            IrNode::Graph(inner) => {
                // Inline: resolve the producers the parent wired to this graph
                // node's boundary ports, then splice the inner graph in with its
                // GraphInputs redirected to them.
                let mut inner_input_refs = Vec::with_capacity(inner.inputs.len());
                for port in &inner.inputs {
                    inner_input_refs.push(self.resolve_pin(view, memo, port)?);
                }
                self.flatten_graph(inner, &inner_input_refs)?
            }
            IrNode::AudioInput(op) => op_ref(self.out.add_operation(OperationDesc::AudioInput(
                OpAudioInputDesc {
                    label: op.label.clone(),
                    input_duration: op.input_duration,
                    output_sample_count: op.output_sample_count,
                },
            ))),
            IrNode::Fft(op) => {
                let audio = self.resolve_pin(view, memo, &op.input_pins.audio)?;
                op_ref(self.out.add_operation(OperationDesc::Fft(OpFftDesc {
                    label: op.label.clone(),
                    audio: InputPin::new(audio),
                    output_sample_count: op.output_sample_count,
                })))
            }
            IrNode::AudioVolume(op) => {
                let audio = self.resolve_pin(view, memo, &op.input_pins.audio)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::AudioVolume(OpAudioVolumeDesc {
                            label: op.label.clone(),
                            audio: InputPin::new(audio),
                        })),
                )
            }
            IrNode::PerChannel(op) => {
                let audio = self.resolve_pin(view, memo, &op.input_pins.audio)?;
                let inner_seq = build_per_channel_inner(&op.inner)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::PerChannel(OpPerChannelDesc {
                            audio: InputPin::new(audio),
                            inner: inner_seq,
                        })),
                )
            }
            IrNode::VideoPlayer(op) => {
                let time = self.resolve_pin(view, memo, &op.input_pins.time)?;
                op_ref(
                    self.out
                        .add_operation(OperationDesc::VideoPlayer(OpVideoPlayerDesc {
                            label: op.label.clone(),
                            path: op.path.clone(),
                            time: InputPin::new(time),
                        })),
                )
            }
            // --- Sources: added to the resolved-on-reference pool ---
            IrNode::Constant(source) => {
                OutputPinRef::Source(self.out.add_source(Source::Constant(source.value.clone())))
            }
            IrNode::Variable(source) => {
                OutputPinRef::Source(self.out.add_source(Source::Variable(source.id.clone())))
            }
            IrNode::Time(source) => OutputPinRef::Source(self.out.add_source(Source::TimeField {
                id: source.id.clone(),
                field: source.field,
            })),
            IrNode::RenderSize(_) => OutputPinRef::Source(self.out.add_source(Source::RenderSize)),
            IrNode::CurrentDate(_) => OutputPinRef::Source(self.out.add_source(Source::Date)),
            IrNode::VertexBufferLayout(_) => {
                return Err("VertexBufferLayout node should only be evaluated via RenderPipeline".into());
            }
            // GraphInput is fed by the enclosing context (the parent's producer).
            IrNode::GraphInput(source) => *view
                .input_refs
                .get(source.slot)
                .ok_or_else(|| format!("GraphInput slot {} has no supplied input", source.slot))?,
        };
        memo.nodes.insert(index, reference);
        Ok(reference)
    }

    /// Resolve a single input pin to its lowered producer reference, erroring if
    /// the pin is left unplugged.
    fn resolve_pin(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        pin: &dyn InputPinView,
    ) -> Result<OutputPinRef> {
        let from = pin
            .from()
            .ok_or_else(|| format!("input pin '{}' is unplugged", pin.name()))?;
        self.resolve_pin_ref(view, memo, from)
    }

    /// Lower an `IrRenderSize` (raw expressions + pins) to a `RenderSizeDesc`
    /// (expressions + resolved producer references).
    fn lower_render_size(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        ir: &IrRenderSize,
    ) -> Result<RenderSizeDesc> {
        let render_size = match &ir.render_size {
            Some(pin) => Some(self.resolve_pin(view, memo, pin)?),
            None => None,
        };
        let variables = ir
            .variables
            .iter()
            .map(|variable| {
                Ok(RenderSizeVariable {
                    name_in_expression: variable.name_in_expression.clone(),
                    from: self.resolve_pin(view, memo, &variable.pin)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(RenderSizeDesc {
            width: ir.width.clone(),
            height: ir.height.clone(),
            render_size,
            variables,
        })
    }

    fn lower_render_pass(
        &mut self,
        view: &GraphView,
        memo: &mut Memo,
        render_pass: &IrnRenderPass,
    ) -> Result<OpRenderPassDesc> {
        let mut bind_groups = Vec::with_capacity(render_pass.bind_groups.len());
        for bind_group in &render_pass.bind_groups {
            let mut entries = Vec::with_capacity(bind_group.entries.len());
            for entry in &bind_group.entries {
                let lowered = match entry {
                    IrBindGroupEntry::UniformBuffer(pin) => {
                        let source = self.resolve_pin(view, memo, pin)?;
                        BindGroupEntryDesc::UniformBuffer(InputPin::new(source))
                    }
                    IrBindGroupEntry::Texture2d { source, filter } => {
                        let resolved = self.resolve_pin(view, memo, source)?;
                        BindGroupEntryDesc::Texture2d(Texture2dDesc {
                            source: InputPin::new(resolved),
                            filter: *filter,
                        })
                    }
                };
                entries.push(lowered);
            }
            bind_groups.push(BindGroupDesc { entries });
        }
        let pipeline = InputPin::new(self.resolve_pin(view, memo, &render_pass.pipeline)?);
        let render_size = InputPin::new(self.resolve_pin(view, memo, &render_pass.render_size)?);
        let mut vertex_buffers = Vec::with_capacity(render_pass.vertex_buffers.len());
        for vb in &render_pass.vertex_buffers {
            vertex_buffers.push(InputPin::new(self.resolve_pin(view, memo, vb)?));
        }
        let depth_texture = if let Some(dt) = &render_pass.depth_texture {
            Some(InputPin::new(self.resolve_pin(view, memo, dt)?))
        } else {
            None
        };
        let index_buffer = if render_pass.index_buffer.from().is_some() {
            Some(InputPin::new(self.resolve_pin(view, memo, &render_pass.index_buffer)?))
        } else {
            None
        };
        Ok(OpRenderPassDesc {
            label: render_pass.label.clone(),
            pipeline,
            bind_groups,
            render_size,
            depth_texture,
            vertex_buffers,
            index_buffer,
        })
    }
}

/// The output reference of a freshly-added lowered operation (single output).
fn op_ref(op: OpIndex) -> OutputPinRef {
    OutputPinRef::Operation { op, output: 0 }
}

/// Whether a node lowers to an operation (vs. a source). Drives the pre-pass that
/// force-adds every operation in node order; sources are added on reference.
fn is_operation(node: &IrNode) -> bool {
    // Exhaustive (no `_`) so a new node variant forces a deliberate choice here.
    match node {
        IrNode::RenderPass(_)
        | IrNode::FrameHistoryRead(_)
        | IrNode::FrameHistoryWrite(_)
        | IrNode::ShaderModule(_)
        | IrNode::RenderPipeline(_)
        | IrNode::FlatColor(_)
        | IrNode::InitDepth(_)
        | IrNode::LoadImage(_)
        | IrNode::VertexBuffer(_)
        | IrNode::IndexBuffer(_)
        | IrNode::UniformBuffer(_)
        | IrNode::RenderSizeExpression(_)
        | IrNode::ResizeImage(_)
        | IrNode::Convert(_)
        | IrNode::Switcher(_)
        | IrNode::Graph(_)
        | IrNode::AudioInput(_)
        | IrNode::Fft(_)
        | IrNode::AudioVolume(_)
        | IrNode::PerChannel(_)
        | IrNode::VideoPlayer(_) => true,
        IrNode::Constant(_)
        | IrNode::Variable(_)
        | IrNode::Time(_)
        | IrNode::RenderSize(_)
        | IrNode::CurrentDate(_)
        | IrNode::VertexBufferLayout(_)
        | IrNode::GraphInput(_) => false,
    }
}

/// Build a `PerChannel` decorator's inner sequence: a single `GraphInput` source
/// (the channel buffer the decorator supplies each iteration) feeding the inner
/// FFT/Volume operation.
fn build_per_channel_inner(inner: &IrNode) -> Result<OpSequenceDesc> {
    let mut seq = OpSequenceDesc::default();
    let channel = OutputPinRef::Source(seq.add_source(Source::GraphInput { slot: 0 }));
    let audio = InputPin::new(channel);
    let op = match inner {
        IrNode::Fft(op) => seq.add_operation(OperationDesc::Fft(OpFftDesc {
            label: op.label.clone(),
            audio,
            output_sample_count: op.output_sample_count,
        })),
        IrNode::AudioVolume(op) => {
            seq.add_operation(OperationDesc::AudioVolume(OpAudioVolumeDesc {
                label: op.label.clone(),
                audio,
            }))
        }
        other => {
            return Err(format!(
                "PerChannel inner operation must be FFT or AudioVolume, got {other:?}"
            )
            .into());
        }
    };
    seq.output = Some(op_ref(op));
    Ok(seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::{ColorValue, IntValue, PathValue};

    fn transparent_generator() -> IrNode {
        let mut graph = IrnGraph::default();
        let color = graph.add_node(IrnConstant::new(ColorValue {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        }));
        let mut flat = IrnFlatColor::default();
        flat.input_pins.color.connect_raw(color);
        flat.input_pins.size.connect(graph.add_node(IrnRenderSize));
        let out = graph.add_node(flat);
        graph.set_output(out);
        graph.into_node()
    }

    /// A `FrameHistoryWrite` capturing a produced image and a `FrameHistoryRead`
    /// serving it back both lower to operations sharing the buffer id; the read's
    /// fallback lowers to its own nested sub-sequence.
    #[test]
    fn lowers_frame_history_read_and_write() {
        let mut graph = IrnGraph::default();
        let history_id = IrConstructionCtx::default().allocate_frame_history_id();

        let mut read = IrnFrameHistoryRead::new(history_id, transparent_generator());
        read.input_pins
            .frames_ago
            .connect(graph.add_node(IrnConstant::new(IntValue(1))));
        let read_node = graph.add_node(read);

        let color = graph.add_node(IrnConstant::new(ColorValue {
            r: 1.,
            g: 0.,
            b: 0.,
            a: 1.,
        }));
        let mut produced = IrnFlatColor::default();
        produced.input_pins.color.connect_raw(color);
        produced
            .input_pins
            .size
            .connect(graph.add_node(IrnRenderSize));
        let produced = graph.add_node(produced);

        let mut write = IrnFrameHistoryWrite::new(history_id, 2);
        write.input_pins.image.connect_raw(produced);
        graph.add_node(write); // a sink; force-resolved as an operation

        graph.set_output(read_node);

        let seq = lower(&graph.into_node()).unwrap();

        let write_desc = seq
            .operations
            .iter()
            .find_map(|op| match op {
                OperationDesc::FrameHistoryWrite(desc) => Some(desc),
                _ => None,
            })
            .expect("expected a FrameHistoryWrite operation");
        assert_eq!(write_desc.history_id, history_id);
        assert_eq!(write_desc.max_frames_ago, 2);

        let read_desc = seq
            .operations
            .iter()
            .find_map(|op| match op {
                OperationDesc::FrameHistoryRead(desc) => Some(desc),
                _ => None,
            })
            .expect("expected a FrameHistoryRead operation");
        assert_eq!(read_desc.history_id, history_id);
        // The fallback is a self-contained sub-sequence with its own output.
        assert!(read_desc.fallback.output.is_some());
        assert!(read_desc
            .fallback
            .operations
            .iter()
            .any(|op| matches!(op, OperationDesc::FlatColor(_))));
    }

    /// Frame-history ids allocated from one construction ctx stay distinct after a
    /// subgraph is inlined into its parent (both share one `OpSequence` / ring
    /// store); program-global allocation makes them unique by construction, with no
    /// per-inline offset.
    #[test]
    fn frame_history_ids_stay_distinct_across_inlined_subgraph() {
        let mut ctx = IrConstructionCtx::default();

        // Inner generator: allocates a buffer id and writes to it.
        let inner_id = ctx.allocate_frame_history_id();
        let mut inner = IrnGraph::default();
        let mut inner_read = IrnFrameHistoryRead::new(inner_id, transparent_generator());
        inner_read
            .input_pins
            .frames_ago
            .connect(inner.add_node(IrnConstant::new(IntValue(1))));
        let inner_read = inner.add_node(inner_read);
        let mut inner_write = IrnFrameHistoryWrite::new(inner_id, 2);
        inner_write.input_pins.image.connect_raw(inner_read);
        inner.add_node(inner_write);
        inner.set_output(inner_read);

        // Parent: allocates a distinct id from the same ctx, writes to it, and inlines `inner`.
        let parent_id = ctx.allocate_frame_history_id();
        assert_ne!(inner_id, parent_id);
        let mut parent = IrnGraph::default();
        let mut parent_read = IrnFrameHistoryRead::new(parent_id, transparent_generator());
        parent_read
            .input_pins
            .frames_ago
            .connect(parent.add_node(IrnConstant::new(IntValue(1))));
        let parent_read = parent.add_node(parent_read);
        let mut parent_write = IrnFrameHistoryWrite::new(parent_id, 2);
        parent_write.input_pins.image.connect_raw(parent_read);
        parent.add_node(parent_write);
        let subgraph = parent.add_node(inner);
        parent.set_output(subgraph);

        let seq = lower(&parent.into_node()).unwrap();

        let history_ids: Vec<u64> = seq
            .operations
            .iter()
            .filter_map(|op| match op {
                OperationDesc::FrameHistoryWrite(desc) => Some(desc.history_id.0),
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
    /// the LoadImage operation is the sequence output.
    #[test]
    fn lowers_a_constant_fed_load_image() {
        let mut graph = IrnGraph::default();
        let path = graph.add_node(IrnConstant::new(PathValue::new("a.png")));
        let mut load_image = IrnLoadImage::new(false);
        load_image.label = Some("load".to_owned());
        load_image.input_pins.path.connect_raw(path);
        let load = graph.add_node(load_image);
        graph.set_output(load);

        let seq = lower(&graph.into_node()).unwrap();

        assert_eq!(seq.operations.len(), 1);
        assert_eq!(seq.sources.len(), 1);
        let OperationDesc::LoadImage(desc) = &seq.operations[0] else {
            panic!("expected LoadImage operation");
        };
        assert_eq!(desc.path.from, OutputPinRef::Source(SourceIndex(0)));
        assert_eq!(
            seq.output,
            Some(OutputPinRef::Operation {
                op: OpIndex(0),
                output: 0
            })
        );
    }

    #[test]
    fn unplugged_pin_is_an_error() {
        let mut graph = IrnGraph::default();
        let load = graph.add_node(IrnLoadImage::new(false));
        graph.set_output(load);
        assert!(lower(&graph.into_node()).is_err());
    }

    /// The shader -> pipeline -> render-pass chain lowers so the render pass's
    /// `pipeline` pin references a `RenderPipeline` op, whose two shader pins
    /// reference `ShaderModule` ops.
    #[test]
    fn lowers_shader_pipeline_render_pass_chain() {
        use runtime::operations::prelude::ShaderStage;
        use runtime::operations::wgpu;

        let mut graph = IrnGraph::default();
        let vertex = graph.add_node(IrnShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
        let fragment = graph.add_node(IrnShaderModule::wgsl("// wgsl", ShaderStage::Fragment));

        let mut pipeline = IrnRenderPipeline::new(wgpu::TextureFormat::Rgba8Unorm, None, vec![]);
        pipeline.input_pins.vertex_shader.connect(vertex);
        pipeline.input_pins.fragment_shader.connect(fragment);
        let pipeline_node = graph.add_node(pipeline);

        let render_size = graph.add_node(IrnRenderSize);
        let mut render_pass = IrnRenderPass::new(None, vec![]);
        render_pass.pipeline.connect(pipeline_node);
        render_pass.render_size.connect(render_size);
        let output = graph.add_node(render_pass);
        graph.set_output(output);

        let seq = lower(&graph.into_node()).unwrap();

        // The render pass's pipeline pin -> a RenderPipeline op.
        let render_pass_desc = seq
            .operations
            .iter()
            .find_map(|op| match op {
                OperationDesc::RenderPass(desc) => Some(desc),
                _ => None,
            })
            .expect("expected a RenderPass operation");
        let OutputPinRef::Operation {
            op: pipeline_op, ..
        } = render_pass_desc.pipeline.from
        else {
            panic!("pipeline pin should be fed by an operation");
        };
        let OperationDesc::RenderPipeline(pipeline_desc) = &seq.operations[pipeline_op.0] else {
            panic!("pipeline pin should reference a RenderPipeline op");
        };

        // The pipeline's two shader pins -> ShaderModule ops.
        for shader_pin in [
            pipeline_desc.vertex_shader.from,
            pipeline_desc.fragment_shader.from,
        ] {
            let OutputPinRef::Operation { op, .. } = shader_pin else {
                panic!("shader pin should be fed by an operation");
            };
            assert!(matches!(
                seq.operations[op.0],
                OperationDesc::ShaderModule(_)
            ));
        }
    }

    /// The backend computes the uniform fields' std140 byte layout at lowering:
    /// a float at 0, a vec4 aligned to 16, struct span 32.
    #[test]
    fn lowers_uniform_buffer_with_computed_layout() {
        use variables::prelude::VariableId;

        let mut graph = IrnGraph::default();
        let float_var = graph.add_variable_node(VariableId("a".to_owned()), DataType::Float);
        let vec4_var = graph.add_variable_node(VariableId("b".to_owned()), DataType::Vec4);

        let mut float_pin = ErasedValuePin::new("a", DataType::Float);
        float_pin.set_from(Some(float_var));
        let mut vec4_pin = ErasedValuePin::new("b", DataType::Vec4);
        vec4_pin.set_from(Some(vec4_var));

        let ubo = graph.add_node(IrnUniformBuffer {
            label: Some("ubo".to_owned()),
            uniforms: vec![float_pin, vec4_pin],
        });
        graph.set_output(ubo);

        let seq = lower(&graph.into_node()).unwrap();
        let desc = seq
            .operations
            .iter()
            .find_map(|op| {
                if let OperationDesc::UniformBuffer(desc) = op {
                    Some(desc)
                } else {
                    None
                }
            })
            .expect("expected a UniformBuffer operation");

        assert_eq!(
            desc.uniforms.iter().map(|u| u.offset).collect::<Vec<_>>(),
            vec![0, 16]
        );
        assert_eq!(desc.size, 32);
    }

    /// A render-size expression reads no ambient state: its `$WIDTH`/`$HEIGHT` and
    /// each `$name` resolve to source-fed pins (resolved on reference).
    #[test]
    fn lowers_render_size_expression_to_source_fed_pins() {
        use variables::prelude::VariableId;

        let mut graph = IrnGraph::default();

        let render_size_source = graph.add_node(IrnRenderSize);
        let mut render_size_pin = IrInputPin::new("render_size");
        render_size_pin.connect(render_size_source);

        let variable_source =
            graph.add_variable_node(VariableId("scale".to_owned()), DataType::Float);
        let mut variable_pin = ErasedValuePin::new("scale", DataType::Float);
        variable_pin.set_from(Some(variable_source));

        let expr = graph.add_node(IrnRenderSizeExpression {
            label: Some("size".to_owned()),
            render_size: IrRenderSize {
                width: Some("$WIDTH * $scale".to_owned()),
                height: None,
                render_size: Some(render_size_pin),
                variables: vec![IrRenderSizeVariable {
                    name_in_expression: "scale".to_owned(),
                    pin: variable_pin,
                }],
            },
        });
        graph.set_output(expr);

        let seq = lower(&graph.into_node()).unwrap();
        let desc = seq
            .operations
            .iter()
            .find_map(|op| match op {
                OperationDesc::RenderSize(desc) => Some(desc),
                _ => None,
            })
            .expect("expected a RenderSize operation");

        assert!(
            matches!(desc.render_size.render_size, Some(OutputPinRef::Source(_))),
            "render-size pin should be fed by a source, not read ambiently"
        );
        assert_eq!(desc.render_size.variables.len(), 1);
        assert_eq!(desc.render_size.variables[0].name_in_expression, "scale");
        assert!(matches!(
            desc.render_size.variables[0].from,
            OutputPinRef::Source(_)
        ));
    }
}
