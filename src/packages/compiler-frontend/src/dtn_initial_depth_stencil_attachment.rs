use compiler_backend::ir::*;
use runtime::operations::prelude::{DataType, DtyDepthStencilAttachment, DtyFloat, DtyImageSize};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::FloatValue;

/// The depth every fresh depth buffer starts at: nothing has been drawn, so every
/// pixel is as far away as possible and any geometry passes `Less`.
const FAR_PLANE: f32 = 1.0;

/// A fresh depth texture of `size` and `format` wrapped in a depth attachment that
/// clears at the pass's start - the common case for a pass that owns its depth
/// buffer. For cross-pass depth reuse, wire a `DtnDepthStencilAttachment` by hand
/// instead (no clear value -> the pass loads the incoming depth).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnInitialDepthStencilAttachment {
    pub label: Option<String>,
    format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
    /// Absent (the default) clears to the far plane - what a fresh depth buffer
    /// wants almost every time. Add the pin via `set_clear_depth` to clear to
    /// something else; an *unplugged* pin is an error, as everywhere.
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl DtnInitialDepthStencilAttachment {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        dtn_initial_depth_stencil_attachment_with_pins!({
            label: None,
            format,
            clear_depth: None,
        })
    }

    /// Clear to `producer`'s depth instead of the far plane.
    pub fn set_clear_depth<P: ConnectInto<DtyFloat>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin("clear_depth", producer);
        self.clear_depth = Some(pin);
        result
    }

    /// Feeds `DataNode::output_pins`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pins_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new(
            "attachment",
            DataType::DepthStencilAttachment,
        )]
    }
}

impl TypedDataNode for DtnInitialDepthStencilAttachment {
    type Outputs = Result<OutputPin<DtyDepthStencilAttachment>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let size = self
            .size
            .producer()
            .ok_or("the 'size' pin is unplugged - connect it before expand_into")?;
        let clear_depth = match &self.clear_depth {
            Some(pin) => pin
                .producer()
                .ok_or("the 'clear_depth' pin is unplugged - connect it before expand_into")?,
            None => graph.add_node_constant(FloatValue(FAR_PLANE)),
        };

        let mut depth = DtnUninitializedDepth::new(self.format);
        depth.size.connect(size);
        let depth = graph.add_node(depth);

        let mut attachment = DtnDepthStencilAttachment::new();
        attachment.label = self.label;
        attachment.depth.connect(depth);
        attachment.set_clear_depth(clear_depth);
        Ok(graph.add_node(attachment))
    }
}
