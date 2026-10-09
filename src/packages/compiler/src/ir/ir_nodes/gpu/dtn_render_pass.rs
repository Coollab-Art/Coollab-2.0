use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{ConnectInto, InputPin, OutputPinSpec, OutputPins, connected_pin};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct BindGroupSlot {
    pub group_index: u32,
    pub bind_group: InputPin<DtyBindGroup>,
}

#[derive(Debug, Clone, DataNode)]
pub struct DtnRenderPass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyRenderPipeline>,
    pub render_size: InputPin<DtyImageSize>,
    /// Order-independent; each bind group carries the `@group(N)` it is set at.
    /// An empty group simply has no entry.
    #[data_node(pin_in = "bind_group")]
    pub(crate) bind_groups: Vec<BindGroupSlot>,
    pub(crate) depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    /// Order-*dependent*, unlike `bind_groups`: slot N is the fragment shader's
    /// `@location(N)`, and must line up with the connected pipeline's Nth
    /// `color_targets` entry. This node holds no shader to check that against -
    /// it only sees a `RenderPipeline` through a pin - so a caller assembling one
    /// by hand owns the correspondence. `DtnMeshPass` is the composite that
    /// reflects the fragment stage and resolves attachments by name, and it is
    /// what feeds these in location order. See `147-Color Attachments by Name.md`.
    ///
    /// Each attachment's name becomes the matching output pin's name.
    pub(crate) color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub(crate) vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub(crate) index_buffer: Option<InputPin<DtyIndexBuffer>>,
    /// The (inclusive) lower bound of the drawn range. Unset = 0.
    pub(crate) vertex_start: Option<InputPin<DtyInt>>,
    /// The (exclusive) upper bound of the drawn range; with `vertex_start` unset
    /// or 0, this is the number of vertices (or indices) drawn. Absent means
    /// "everything the buffers hold", which each buffer answers for itself -
    /// the index count when indices are bound, else the count the per-vertex
    /// buffers agree on. Connect it for a sub-range or an animated one.
    pub(crate) vertex_end: Option<InputPin<DtyInt>>,
    pub(crate) instance_start: Option<InputPin<DtyInt>>,
    pub(crate) instance_end: Option<InputPin<DtyInt>>,
}

impl DtnRenderPass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a bind group at `@group(N)` (pin named `bind_group_N` after it).
    /// Order-independent; an empty group simply has no entry. Codegen errors on
    /// a group the pipeline's layout doesn't declare, or set twice.
    pub fn add_bind_group<P: ConnectInto<DtyBindGroup>>(
        &mut self,
        group_index: u32,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(format!("bind_group_{group_index}"), producer);
        self.bind_groups.push(BindGroupSlot {
            group_index,
            bind_group: pin,
        });
        result
    }

    /// Add a color attachment the pass renders into. `name` also names the
    /// matching output pin (select it later with `output_pin_named(name)`).
    /// Returns `()` for a statically-typed producer, `Result` for a
    /// runtime-typed one (e.g. another pass's `output_pin_named(name)`).
    pub fn add_color_attachment<P: ConnectInto<DtyColorAttachment>>(
        &mut self,
        name: impl Into<String>,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(name, producer);
        self.color_attachments.push(pin);
        result
    }

    /// Add a vertex buffer (auto-named `vertex_buffer_N`).
    pub fn add_vertex_buffer<P: ConnectInto<DtyVertexBuffer>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin(
            format!("vertex_buffer_{}", self.vertex_buffers.len()),
            producer,
        );
        self.vertex_buffers.push(pin);
        result
    }
}

impl DtnRenderPass {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let mut pins: Vec<OutputPinSpec> = self
            .color_attachments
            .iter()
            .map(|pin| OutputPinSpec::new(pin.name.clone(), DataType::Image))
            .collect();
        if self.depth_stencil_attachment.is_some() {
            pins.push(OutputPinSpec::new("depth", DataType::Depth));
        }
        pins
    }
}

/// Multi-output: `add_node` hands back a `OutputPins`; select an output with
/// `output_pin_named(name)` (or `output_pin()` when there is exactly one).
/// See `125-Multi-Output Operations.md`.
impl IntoIrNode for DtnRenderPass {
    fn into_node(self) -> IrNode {
        IrNode::RenderPass(Box::new(self))
    }
}

impl TypedDataNode for DtnRenderPass {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let node = self.into_node();
        let index = graph.add_erased_node(node.clone());
        OutputPins::of_node(index, &node)
    }
}
