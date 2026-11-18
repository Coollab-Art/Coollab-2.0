use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyColor, DtyColorAttachment, DtyImageSize};
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::Encoding;
use utils::Result;

/// A fresh `encoding` image of `size` wrapped in a color attachment that clears to
/// `clear_color` at the pass's start - the common case for a pass that owns its
/// color target. For cross-pass reuse, wire a `DtnColorAttachment` by hand instead
/// (no clear color -> the pass loads the incoming image).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnInitialColorAttachment {
    pub label: Option<String>,
    encoding: Encoding,
    /// `None` stores it in its encoding's format (`texture_format_of`).
    format: Option<wgpu::TextureFormat>,
    pub size: InputPin<DtyImageSize>,
    pub clear_color: InputPin<DtyColor>,
}

impl DtnInitialColorAttachment {
    pub fn new(encoding: Encoding) -> Self {
        dtn_initial_color_attachment_with_pins!({
            label: None,
            encoding,
            format: None,
        })
    }

    /// Stored as `format`: an `*Srgb` view of its encoding's, for a pass the
    /// hardware encodes into.
    pub fn stored_as(self, format: wgpu::TextureFormat) -> Self {
        Self {
            format: Some(format),
            ..self
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("attachment", DataType::COLOR_ATTACHMENT)]
    }
}

impl TypedDataNode for DtnInitialColorAttachment {
    type Outputs = Result<OutputPin<DtyColorAttachment>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let size = self.size.require_producer()?;
        let clear_color = self.clear_color.require_producer()?;

        let image = {
            let format = match self.format {
                Some(format) => format,
                None => texture_format_of(&self.encoding)?,
            };
            let mut image = DtnUninitializedImage::stored_as(self.encoding, format);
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
