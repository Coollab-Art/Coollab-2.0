use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpColorAttachmentDesc {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub clear_color: Option<InputPin<DtyColor>>,
}

impl OpColorAttachmentDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut res = vec![self.image.from];
        if let Some(c) = &self.clear_color {
            res.push(c.from);
        }
        res
    }
}

pub type OpColorAttachment = OpColorAttachmentDesc;

impl Operation for OpColorAttachmentDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ColorAttachment")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        // Resolve image
        let image = ctx.resolve(&self.image)?;

        // Resolve optional clear color
        let load = match &self.clear_color {
            Some(clear_color) => {
                let color = ctx.resolve(clear_color)?;
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: color.r as f64,
                    g: color.g as f64,
                    b: color.b as f64,
                    a: color.a as f64,
                })
            }
            // Pin is disconnected, default to Load
            None => wgpu::LoadOp::Load,
        };
        let ops = wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        };

        Ok(vec![Data::ColorAttachment(ColorAttachmentData {
            image,
            ops,
        })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu // Resolving the attachment info doesn't queue GPU commands itself
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
