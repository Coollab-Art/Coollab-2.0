use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value};

#[derive(Debug, Clone)]
pub struct OpImageSizeDesc {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
}

impl OpImageSizeDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.image.from]
    }
}

pub type OpImageSize = OpImageSizeDesc;

impl Operation for OpImageSizeDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ImageSize")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let size = match ctx.resolve_data(self.image.from)? {
            Data::Image(image) => image.size()?,
            other => {
                return Err(
                    format!("image pin fed by non-image data {other:?} (compiler bug)").into(),
                );
            }
        };
        Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu // TODO(OpKind) OpImageSize flush wart — a CPU op reading only texture metadata still triggers the encoder flush when it depends on a GPU producer (every frame for animated image inputs). Invisible in snapshots; worth remembering if profiling ever shows mid-frame submits. Fix would be a metadata-read that doesn't count as "CPU consuming GPU output" — don't build it until measured.
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
