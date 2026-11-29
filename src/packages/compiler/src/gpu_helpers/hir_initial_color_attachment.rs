use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{
    DataType, DtyColor, DtyColorAttachment, DtyImageEncoding, DtyImageSize,
};
use slots::{Encoding, LeafType};
use utils::Result;

/// A fresh `encoding` image of `size` wrapped in a color attachment that clears to
/// `clear_color` at the pass's start - the common case for a pass that owns its
/// color target. For cross-pass reuse, wire a `HirColorAttachment` by hand instead
/// (no clear color -> the pass loads the incoming image).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirInitialColorAttachment {
    pub label: Option<String>,
    #[hir_node(pin_group)]
    encoding: EncodingSlot,
    pub size: InputPin<DtyImageSize>,
    #[hir_node(accepts_cpu_value)]
    pub clear_color: InputPin<DtyColor>,
}

impl HirInitialColorAttachment {
    /// Errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Result<Self> {
        Ok(Self::of(EncodingSlot::fixed(encoding)?))
    }

    /// Of an image of `image_type`, in the encoding `encoding` gives at
    /// runtime.
    pub fn encoded_from_pin(
        image_type: LeafType,
        encoding: OutputPin<DtyImageEncoding>,
    ) -> Result<Self> {
        Ok(Self::of(EncodingSlot::from_pin(image_type, encoding)?))
    }

    fn of(encoding: EncodingSlot) -> Self {
        hir_initial_color_attachment_with_pins!({
            label: None,
            encoding,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("attachment", DataType::COLOR_ATTACHMENT)]
    }
}

impl TypedHirNode for HirInitialColorAttachment {
    type Outputs = Result<OutputPin<DtyColorAttachment>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let size = self.size.require_producer()?;
        let clear_color = self.clear_color.require_producer()?;

        let image = {
            let mut image = HirUninitializedImage::of(self.encoding);
            image.size.connect(size);
            graph.add_node(image)
        };

        let mut attachment = HirColorAttachment::new();
        attachment.label = self.label;
        attachment.image.connect(image)?;
        attachment.set_clear_color(clear_color);
        Ok(graph.add_node(attachment))
    }
}
