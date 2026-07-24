use compiler_backend::ir::{
    IrnColorAttachment, IrnConstant, IrnGraph, IrnUninitializedImage, NodeRef, OutputPin,
};
use runtime::operations::prelude::{DtyColorAttachment, DtyImageSize};
use runtime::operations::wgpu;
use values::prelude::ColorValue;

/// Creates an uninitialized `format` image of `size` wrapped in a color
/// attachment that clears to `clear_color` at the pass's start - the common case
/// for a pass that owns its color target. For cross-pass reuse, wire an
/// `IrnColorAttachment` by hand instead (no clear color -> the pass loads the
/// incoming image).
pub fn initial_color_attachment(
    graph: &mut IrnGraph,
    size: impl Into<OutputPin<DtyImageSize>>,
    format: wgpu::TextureFormat,
    clear_color: ColorValue,
) -> NodeRef<DtyColorAttachment> {
    let mut init_color = IrnUninitializedImage::new(format);
    init_color.input_pins.size.connect(size.into());
    let init_color = graph.add_node(init_color);

    let mut color_attachment = IrnColorAttachment::new();
    color_attachment.input_pins.image.connect(init_color);
    color_attachment.set_clear_color(graph.add_node(IrnConstant::new(clear_color)));
    graph.add_node(color_attachment)
}
