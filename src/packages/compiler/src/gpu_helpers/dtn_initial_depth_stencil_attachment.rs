use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyDepthStencilAttachment, DtyImageSize, DtyNumber};
use runtime::operations::wgpu;
use slots::prelude::NumberValue;
use utils::Result;

/// The depth every fresh depth buffer starts at: nothing has been drawn, so every
/// pixel is as far away as possible and any geometry passes `Less`.
const FAR_PLANE: f64 = 1.0;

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
    /// wants almost every time. Add the pin with `set_clear_depth` to clear to
    /// something else.
    pub(crate) clear_depth: Option<InputPin<DtyNumber>>,
}

impl DtnInitialDepthStencilAttachment {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        dtn_initial_depth_stencil_attachment_with_pins!({
            label: None,
            format,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new(
            "attachment",
            DataType::DEPTH_STENCIL_ATTACHMENT,
        )]
    }
}

impl TypedDataNode for DtnInitialDepthStencilAttachment {
    type Outputs = Result<OutputPin<DtyDepthStencilAttachment>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let size = self.size.require_producer()?;
        let clear_depth = match &self.clear_depth {
            Some(pin) => pin.require_producer()?,
            None => graph.add_node(DtnConstant::new(NumberValue(FAR_PLANE))),
        };

        let depth = {
            let mut depth = DtnUninitializedDepth::new(self.format);
            depth.size.connect(size);
            graph.add_node(depth)
        };

        let mut attachment = DtnDepthStencilAttachment::new();
        attachment.label = self.label;
        attachment.depth.connect(depth);
        attachment.set_clear_depth(clear_depth);
        Ok(graph.add_node(attachment))
    }
}
