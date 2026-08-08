use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyColor, DtyColorAttachment, DtyImageSize};
use runtime::operations::wgpu;
use utils::Result;

/// A fresh `format` image of `size` wrapped in a color attachment that clears to
/// `clear_color` at the pass's start - the common case for a pass that owns its
/// color target. For cross-pass reuse, wire a `DtnColorAttachment` by hand instead
/// (no clear color -> the pass loads the incoming image).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnInitialColorAttachment {
    pub label: Option<String>,
    format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
    pub clear_color: InputPin<DtyColor>,
}

impl DtnInitialColorAttachment {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        dtn_initial_color_attachment_with_pins!({
            label: None,
            format,
        })
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("attachment", DataType::ColorAttachment)]
    }
}

impl TypedDataNode for DtnInitialColorAttachment {
    type Outputs = Result<OutputPin<DtyColorAttachment>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let size = self
            .size
            .producer()
            .ok_or("the 'size' pin is unplugged - connect it before expand_into")?;
        let clear_color = self
            .clear_color
            .producer()
            .ok_or("the 'clear_color' pin is unplugged - connect it before expand_into")?;

        let image = {
            let mut image = DtnUninitializedImage::new(self.format);
            image.size.connect(size);
            graph.add_node(image)
        };

        let mut attachment = DtnColorAttachment::new();
        attachment.label = self.label;
        attachment.image.connect(image);
        attachment.set_clear_color(clear_color);
        Ok(graph.add_node(attachment))
    }
}
