use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{
    DataType, DtyColor, DtyColorAttachment, DtyImageEncoding, DtyImageSize,
};
use slots::{Encoding, SimpleType};
use utils::Result;

/// A fresh `encoding` image of `size` wrapped in a color attachment that clears to
/// `clear_color` at the pass's start - the common case for a pass that owns its
/// color target. For cross-pass reuse, wire a `DtnColorAttachment` by hand instead
/// (no clear color -> the pass loads the incoming image).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnInitialColorAttachment {
    pub label: Option<String>,
    #[data_node(pin_group)]
    encoding: EncodingSlot,
    pub size: InputPin<DtyImageSize>,
    pub clear_color: InputPin<DtyColor>,
}

impl DtnInitialColorAttachment {
    /// Expanding it errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Self {
        Self::of(EncodingSlot::Fixed { encoding })
    }

    /// Of an image of `image_type`, in the encoding `encoding` gives at
    /// runtime (the join of the images its pass renders from), which its
    /// pipeline's target takes too (`add_color_target_of_encoding`).
    pub fn encoded_by(
        image_type: SimpleType,
        encoding: OutputPin<DtyImageEncoding>,
    ) -> Result<Self> {
        Ok(Self::of(EncodingSlot::from_pin(image_type, encoding)?))
    }

    fn of(encoding: EncodingSlot) -> Self {
        dtn_initial_color_attachment_with_pins!({
            label: None,
            encoding,
        })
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
            let mut image = match self.encoding {
                EncodingSlot::Fixed { encoding } => DtnUninitializedImage::new(encoding)?,
                encoded_at_runtime => DtnUninitializedImage::of(encoded_at_runtime),
            };
            image.size.connect(size);
            graph.add_node(image)
        };

        let mut attachment = DtnColorAttachment::new();
        attachment.label = self.label;
        attachment.image.connect(image)?;
        attachment.set_clear_color(clear_color);
        Ok(graph.add_node(attachment))
    }
}
