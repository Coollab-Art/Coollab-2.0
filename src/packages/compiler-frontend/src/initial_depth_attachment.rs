use compiler_backend::ir::{
    IrnConstant, IrnDepthAttachment, IrnGraph, IrnInitDepth, NodeRef, OutputPin,
};
use runtime::operations::prelude::{DtyDepthAttachment, DtyImageSize};
use runtime::operations::wgpu;
use values::prelude::FloatValue;

/// Creates an uninitialized depth texture of `size` and `format` wrapped in a
/// depth attachment that clears to 1.0 (the far plane) at the pass's start - the
/// common case for a pass that owns its depth buffer. Returns the attachment node
/// to feed `render_pass.set_depth_attachment(...)`. For cross-pass depth reuse,
/// wire an `IrnDepthAttachment` by hand instead (no clear value -> the pass loads
/// the incoming depth).
pub fn initial_depth_attachment(
    graph: &mut IrnGraph,
    size: impl Into<OutputPin<DtyImageSize>>,
    format: wgpu::TextureFormat,
) -> NodeRef<DtyDepthAttachment> {
    let mut init_depth = IrnInitDepth::new(format);
    init_depth.input_pins.size.connect(size.into());
    let init_depth = graph.add_node(init_depth);

    let mut depth_attachment = IrnDepthAttachment::new();
    depth_attachment.input_pins.depth.connect(init_depth);
    depth_attachment.set_clear_depth(graph.add_node(IrnConstant::new(FloatValue(1.0))));
    graph.add_node(depth_attachment)
}
