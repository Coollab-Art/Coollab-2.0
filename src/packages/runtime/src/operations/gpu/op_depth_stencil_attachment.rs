use crate::prelude::*;
use values::prelude::Value;

/// Resolves a depth texture + its load/clear ops into a `Data::DepthStencilAttachment`
/// for the render pass. Mirror of `OpColorAttachment`. See
/// `128-Depth-Stencil Attachment.md`.
#[derive(Debug, Clone)]
pub struct OpDepthStencilAttachmentDesc {
    pub label: Option<String>,
    pub depth: InputPin<DtyDepth>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl OpDepthStencilAttachmentDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut res = vec![self.depth.from];
        if let Some(clear_depth) = &self.clear_depth {
            res.push(clear_depth.from);
        }
        res
    }
}

pub type OpDepthStencilAttachment = OpDepthStencilAttachmentDesc;

impl Operation for OpDepthStencilAttachmentDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("DepthStencilAttachment")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let image = {
            let value = ctx.resolve_data(self.depth.from)?;
            let Data::Image(image) = value else {
                return Err(format!(
                    "DepthStencilAttachment depth pin fed by non-Image value {value:?} (compiler bug)"
                )
                .into());
            };
            image
        };

        // A connected clear value clears the depth to it; otherwise the pass loads
        // (preserves) the incoming depth - the cross-pass depth-reuse case.
        let load = match &self.clear_depth {
            Some(clear_depth) => {
                let value = ctx.resolve_value(clear_depth.from)?;
                let Value::Float(clear) = value else {
                    return Err(format!(
                        "DepthStencilAttachment clear_depth pin fed by non-Float value {value:?} (compiler bug)"
                    )
                    .into());
                };
                wgpu::LoadOp::Clear(clear.0 as f32)
            }
            None => wgpu::LoadOp::Load,
        };

        Ok(vec![Data::DepthStencilAttachment(
            DepthStencilAttachmentData {
                image,
                depth_ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            },
        )])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu // Resolving the attachment info doesn't queue GPU commands itself
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
