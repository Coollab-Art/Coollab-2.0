use crate::ir::{
    ConnectInto, InputPin, InputPinView, IntoIrNode, IrNode, DataNode, OutputPinSpec, NodeHandle,
    NodeIndex, connected_pin,
};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct DtnRenderPass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyRenderPipeline>,
    pub render_size: InputPin<DtyImageSize>,
    /// Order-independent; each bind group's `@group(N)` index is derived at
    /// codegen from the `DtnBindGroupLayout` it was built on. An empty group
    /// simply has no entry.
    pub(crate) bind_groups: Vec<InputPin<DtyBindGroup>>,
    pub(crate) depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    /// Each attachment's name becomes the matching output pin's name.
    pub(crate) color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub(crate) vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub(crate) index_buffer: Option<InputPin<DtyIndexBuffer>>,
    /// The (inclusive) lower bound of the drawn range. Unset = 0.
    pub(crate) vertex_start: Option<InputPin<DtyUint>>,
    /// The (exclusive) upper bound of the drawn range.
    /// When vertex_start is not set or set to 0, this corresponds to the number of vertices drawn.
    pub vertex_end: InputPin<DtyUint>,
    pub(crate) instance_start: Option<InputPin<DtyUint>>,
    pub(crate) instance_end: Option<InputPin<DtyUint>>,
}

impl Default for DtnRenderPass {
    fn default() -> Self {
        Self {
            label: None,
            pipeline: InputPin::new("pipeline"),
            render_size: InputPin::new("render_size"),
            bind_groups: Vec::new(),
            depth_stencil_attachment: None,
            color_attachments: Vec::new(),
            vertex_buffers: Vec::new(),
            index_buffer: None,
            vertex_end: InputPin::new("vertex_end"),
            vertex_start: None,
            instance_start: None,
            instance_end: None,
        }
    }
}

impl DtnRenderPass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a bind group (auto-named `bind_group_N`). Its `@group(N)` index is
    /// derived from the `DtnBindGroupLayout` it was built on. Order-independent;
    /// an empty group simply has no entry.
    pub fn add_bind_group<P: ConnectInto<DtyBindGroup>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin(format!("bind_group_{}", self.bind_groups.len()), producer);
        self.bind_groups.push(pin);
        result
    }

    /// Add a color attachment the pass renders into. `name` also names the
    /// matching output pin (select it later with `output_pin_named(name)`).
    /// Returns `()` for a statically-typed producer, `Result` for a
    /// runtime-typed one (e.g. another pass's `output_pin_named`).
    pub fn add_color_attachment<P: ConnectInto<DtyColorAttachment>>(
        &mut self,
        name: impl Into<String>,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(name, producer);
        self.color_attachments.push(pin);
        result
    }

    /// Set the depth attachment the pass renders into.
    /// Returns `()` for a statically-typed producer, `Result` for a
    /// runtime-typed one (e.g. another pass's `output_pin_named`).
    pub fn set_depth_stencil_attachment<P: ConnectInto<DtyDepthStencilAttachment>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin("depth", producer);
        self.depth_stencil_attachment = Some(pin);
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

    /// Set the index buffer, switching the pass to an indexed draw. Without it
    /// the pass draws non-indexed.
    pub fn set_index_buffer<P: ConnectInto<DtyIndexBuffer>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("index_buffer", producer);
        self.index_buffer = Some(pin);
        result
    }

    /// Set the (inclusive) lower bound of the drawn range (vertices for a
    /// non-indexed draw, indices for an indexed one). Unset = 0.
    pub fn set_vertex_start<P: ConnectInto<DtyUint>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("vertex_start", producer);
        self.vertex_start = Some(pin);
        result
    }

    /// Set the (inclusive) lower bound of the instance range drawn.
    pub fn set_instance_start<P: ConnectInto<DtyUint>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("instance_start", producer);
        self.instance_start = Some(pin);
        result
    }

    /// Set the (exclusive) upper bound of the instance range drawn.
    pub fn set_instance_end<P: ConnectInto<DtyUint>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("instance_end", producer);
        self.instance_end = Some(pin);
        result
    }
}

impl DataNode for DtnRenderPass {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.pipeline];
        pins.extend(
            self.bind_groups
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins.push(&self.render_size);
        pins.push(&self.vertex_end);
        if let Some(pin) = &self.depth_stencil_attachment {
            pins.push(pin as &dyn InputPinView);
        }
        pins.extend(
            self.color_attachments
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffers
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        if let Some(pin) = &self.index_buffer {
            pins.push(pin as &dyn InputPinView);
        }
        if let Some(pin) = &self.vertex_start {
            pins.push(pin as &dyn InputPinView);
        }
        if let Some(pin) = &self.instance_end {
            pins.push(pin as &dyn InputPinView);
        }
        if let Some(pin) = &self.instance_start {
            pins.push(pin as &dyn InputPinView);
        }
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.pipeline];
        pins.extend(
            self.bind_groups
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins.push(&mut self.render_size);
        pins.push(&mut self.vertex_end);
        if let Some(pin) = &mut self.depth_stencil_attachment {
            pins.push(pin as &mut dyn InputPinView);
        }
        pins.extend(
            self.color_attachments
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffers
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        if let Some(pin) = &mut self.index_buffer {
            pins.push(pin as &mut dyn InputPinView);
        }
        if let Some(pin) = &mut self.vertex_start {
            pins.push(pin as &mut dyn InputPinView);
        }
        if let Some(pin) = &mut self.instance_end {
            pins.push(pin as &mut dyn InputPinView);
        }
        if let Some(pin) = &mut self.instance_start {
            pins.push(pin as &mut dyn InputPinView);
        }
        pins
    }
    /// One image output per color attachment (named after the attachment pin),
    /// plus `"depth"` when a depth texture is attached.
    fn output_pins(&self) -> Vec<OutputPinSpec> {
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

/// Multi-output: `add_node` hands back a `NodeHandle`; select an output with
/// `output_pin_named` (or `output_pin()` when there is exactly one).
/// See `125-Multi-Output Operations.md`.
impl IntoIrNode for DtnRenderPass {
    type Outputs = NodeHandle;
    fn into_node(self) -> IrNode {
        IrNode::RenderPass(Box::new(self))
    }
    fn make_outputs(base: NodeIndex, node: &IrNode) -> Self::Outputs {
        NodeHandle::new(base, node)
    }
}
