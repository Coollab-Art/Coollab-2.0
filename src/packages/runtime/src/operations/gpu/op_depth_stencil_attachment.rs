use crate::prelude::*;

/// Resolves a depth texture + its load/clear ops into a `Data::DepthStencilAttachment`
/// for the render pass. Mirror of `OpColorAttachment`. See
/// `128-Depth-Stencil Attachment.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDepthStencilAttachment {
    pub label: Option<String>,
    pub depth: InputPin<DtyDepth>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl Execute for OpDepthStencilAttachment {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let image = ctx.resolve(&self.depth)?;

        // A connected clear value clears the depth to it; otherwise the pass loads
        // (preserves) the incoming depth - the cross-pass depth-reuse case.
        let load = match &self.clear_depth {
            Some(clear_depth) => wgpu::LoadOp::Clear(ctx.resolve(clear_depth)?.0 as f32),
            None => wgpu::LoadOp::Load,
        };

        Ok(OpOutput::Ready(vec![Data::DepthStencilAttachment(
            DepthStencilAttachmentData {
                image,
                depth_ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            },
        )]))
    }
}
