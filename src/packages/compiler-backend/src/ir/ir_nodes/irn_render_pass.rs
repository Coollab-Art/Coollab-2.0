use crate::ir::{
    connected_pin, ConnectInto, InputPin, InputPinView, IntoIrNode, IrNode, IrNodeView,
    IrOutputPin, NodeHandle, NodeIndex, OutputPin,
};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct IrnRenderPass {
    pub label: Option<String>,
    /// Number of vertices drawn when no vertex buffer is plugged (fullscreen
    /// triangle / ISF custom-vertex quad); with vertex buffers the count comes
    /// from the first buffer.
    pub vertex_count: u32,
    pub pipeline: InputPin<DtyRenderPipeline>,
    pub render_size: InputPin<DtyImageSize>,
    /// Each bind group paired with the `@group(N)` index it is set at.
    /// Order-independent. An empty group simply has no entry.
    pub(crate) bind_groups: Vec<(u32, InputPin<DtyBindGroup>)>,
    pub(crate) depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    /// Each attachment's name becomes the matching output pin's name.
    pub(crate) color_attachments: Vec<InputPin<DtyColorAttachment>>,
    pub(crate) vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub(crate) index_buffer: Option<InputPin<DtyIndexBuffer>>,
    pub(crate) instance_start: Option<InputPin<DtyUint>>,
    pub(crate) instance_end: Option<InputPin<DtyUint>>,
}

impl IrnRenderPass {
    /// The dynamic-arity bind-group pins are wired here from their producers
    /// (see `89-Operation Pin Constructors.md`), each tagged with its
    /// `@group(N)` index.
    pub fn new(
        label: Option<String>,
        bind_groups: Vec<(u32, OutputPin<DtyBindGroup>)>,
        vertex_count: u32,
    ) -> Self {
        Self {
            label,
            pipeline: InputPin::new("pipeline"),
            bind_groups: bind_groups
                .into_iter()
                .map(|(group_index, producer)| {
                    (
                        group_index,
                        connected_pin(format!("bind_group_{group_index}"), producer).0,
                    )
                })
                .collect(),
            vertex_count,
            render_size: InputPin::new("render_size"),
            depth_stencil_attachment: None,
            color_attachments: Vec::new(),
            vertex_buffers: Vec::new(),
            index_buffer: None,
            instance_end: None,
            instance_start: None,
        }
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
    /// the pass draws non-indexed (`vertex_count` / the first vertex buffer).
    pub fn set_index_buffer<P: ConnectInto<DtyIndexBuffer>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("index_buffer", producer);
        self.index_buffer = Some(pin);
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

impl IrNodeView for IrnRenderPass {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.pipeline];
        pins.extend(
            self.bind_groups
                .iter()
                .map(|(_, pin)| pin as &dyn InputPinView),
        );
        pins.push(&self.render_size);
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
                .map(|(_, pin)| pin as &mut dyn InputPinView),
        );
        pins.push(&mut self.render_size);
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
    fn output_pins(&self) -> Vec<IrOutputPin> {
        let mut pins: Vec<IrOutputPin> = self
            .color_attachments
            .iter()
            .map(|pin| IrOutputPin::new(pin.name.clone(), DataType::Image))
            .collect();
        if self.depth_stencil_attachment.is_some() {
            pins.push(IrOutputPin::new("depth", DataType::Depth));
        }
        pins
    }
}

/// Multi-output: `add_node` hands back a `NodeHandle`; select an output with
/// `output_pin_named` (or `output_pin()` when there is exactly one).
/// See `125-Multi-Output Operations.md`.
impl IntoIrNode for IrnRenderPass {
    type Outputs = NodeHandle;
    fn into_node(self) -> IrNode {
        IrNode::RenderPass(Box::new(self))
    }
    fn make_outputs(base: NodeIndex, node: &IrNode) -> Self::Outputs {
        NodeHandle::new(base, node)
    }
}
