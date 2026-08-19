use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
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
        let image = {
            let value = ctx.resolve_data(self.image.from)?;
            let Data::Image(image) = value else {
                return Err(format!(
                    "ColorAttachment image pin fed by non-Image value {value:?} (compiler bug)"
                )
                .into());
            };
            image
        };

        // Resolve optional clear color
        let ops = if let Some(clear_color) = &self.clear_color {
            if let Ok(color_data) = ctx.resolve_value(clear_color.from) {
                let Value::Color(color) = color_data else {
                    return Err(format!(
                        "ColorAttachment clear_color pin fed by non-Color value {color_data:?} (compiler bug)"
                    )
                    .into());
                };
                wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: color.r as f64,
                        g: color.g as f64,
                        b: color.b as f64,
                        a: color.a as f64,
                    }),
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
