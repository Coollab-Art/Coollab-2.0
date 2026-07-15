use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone)]
pub struct OpDepthStencilAttachmentDesc {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl OpDepthStencilAttachmentDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut res = vec![self.image.from];
        if let Some(c) = &self.clear_depth {
            res.push(c.from);
        }
        res
    }
}

pub type OpDepthStencilAttachment = OpDepthStencilAttachmentDesc;

impl Operation for OpDepthStencilAttachmentDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("DepthStencilAttachment")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        // Resolve image
        let image = {
            let value = ctx.resolve_data(self.image.from)?;
            let Data::Image(image) = value else {
                return Err(format!(
                    "DepthStencilAttachment image pin fed by non-Image value {value:?} (compiler bug)"
                )
                .into());
            };
            image
        };

        // Resolve optional clear depth
        let depth_ops = if let Some(clear_depth) = &self.clear_depth {
            if let Ok(depth_data) = ctx.resolve_value(clear_depth.from) {
                let Value::Float(depth) = depth_data else {
                    return Err(format!(
                        "DepthStencilAttachment clear_depth pin fed by non-Float value {depth_data:?} (compiler bug)"
                    )
                    .into());
                };
                wgpu::Operations {
                    load: wgpu::LoadOp::Clear(depth.0 as f32),
                    store: wgpu::StoreOp::Store,
                }
            } else {
                wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }
            }
        } else {
            // Pin is disconnected or error, default to Load
            wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }
        };

        Ok(Data::DepthStencilAttachment(DepthStencilAttachmentData { image, depth_ops }))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu // Resolving the attachment info doesn't queue GPU commands itself
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
