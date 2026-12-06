use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyColor, DtyColorAttachment, DtyImageSize};
use slots::prelude::ColorValue;
use utils::Result;

/// A fresh image of `size`, stored as `stored`, wrapped in a color attachment that clears to
/// `clear_color` at the pass's start - the common case for a pass that owns its
/// color target. For cross-pass reuse, wire a `HirColorAttachment` by hand instead
/// (no clear color -> the pass loads the incoming image).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirInitialColorAttachment {
    pub label: Option<String>,
    #[hir_node(pin_group)]
    stored: ColorTarget,
    pub size: InputPin<DtyImageSize>,
    #[hir_node(cpu_value_encodings)]
    pub clear_color: InputPin<DtyColor>,
}

impl HirInitialColorAttachment {
    /// Of an image stored as `target` says. Codegen errs for data no texture stores.
    pub fn new(target: impl Into<ColorTarget>) -> Self {
        hir_initial_color_attachment_with_pins!({
            label: None,
            stored: target.into(),
        })
    }

    /// Of an image of `size`, stored as `target` says, cleared to transparent: what a pass owning
    /// its image renders onto (every scene renders onto a transparent background).
    pub fn transparent(
        graph: &mut impl GraphBuilder,
        target: impl Into<ColorTarget>,
        size: impl ConnectInto<DtyImageSize, Output = ()>,
    ) -> Self {
        let mut attachment = Self::new(target);
        attachment.size.connect(size);
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
        attachment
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
            let mut image = HirUninitializedImage::new(self.stored);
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
