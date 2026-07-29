use compiler_backend::ir::{
    IrnConstant, IrnDepthStencilAttachment, IrnGraph, IrnUninitializedDepth, NodeRef, OutputPin,
};
use runtime::operations::prelude::{DtyDepthStencilAttachment, DtyImageSize};
use runtime::operations::wgpu;
use values::prelude::FloatValue;

/// Creates an uninitialized depth texture of `size` and `format` wrapped in a
/// depth attachment that clears to 1.0 (the far plane) at the pass's start - the
/// common case for a pass that owns its depth buffer. Returns the attachment node
/// to feed `render_pass.set_depth_stencil_attachment(...)`. For cross-pass depth reuse,
/// wire an `IrnDepthStencilAttachment` by hand instead (no clear value -> the pass loads
/// the incoming depth).
pub fn initial_depth_stencil_attachment(
    graph: &mut IrnGraph,
    size: impl Into<OutputPin<DtyImageSize>>,
    format: wgpu::TextureFormat,
) -> NodeRef<DtyDepthStencilAttachment> {
    let mut uninitialized_depth = IrnUninitializedDepth::new(format);
    uninitialized_depth.input_pins.size.connect(size.into());
    let uninitialized_depth = graph.add_node(uninitialized_depth);

    let mut depth_stencil_attachment = IrnDepthStencilAttachment::new();
    depth_stencil_attachment
        .input_pins
        .depth
        .connect(uninitialized_depth);
    depth_stencil_attachment.set_clear_depth(graph.add_node(IrnConstant::new(FloatValue(1.0))));
    graph.add_node(depth_stencil_attachment)
}
