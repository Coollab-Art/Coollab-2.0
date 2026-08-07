use crate::prelude::*;
use utils::ImageSize;
use values::prelude::*;

/// Each dimension clamped to at least one pixel:
/// a zero-sized texture is never what the author meant, and the GPU rejects it.
#[derive(Debug, Clone)]
pub struct OpImageSizeFromComponentsDesc {
    pub label: Option<String>,
    pub width: InputPin<DtyUint>,
    pub height: InputPin<DtyUint>,
}

impl OpImageSizeFromComponentsDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.width.from, self.height.from]
    }
}

pub type OpImageSizeFromComponents = OpImageSizeFromComponentsDesc;

impl Operation for OpImageSizeFromComponentsDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Image Size")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let resolve = |from| -> Result<u32> {
            let value = ctx.resolve_value(from)?;
            let Value::Uint(component) = &value else {
                return Err(format!(
                    "image-size component pin fed by non-Uint value {:?} (compiler bug)",
                    DataType::of_value(&value)
                )
                .into());
            };
            Ok(component.0.max(1))
        };
        let size = ImageSize {
            width: resolve(self.width.from)?,
            height: resolve(self.height.from)?,
        };
        Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
