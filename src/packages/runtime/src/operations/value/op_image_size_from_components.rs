use crate::prelude::*;
use utils::ImageSize;
use values::prelude::*;

/// A dimension outside `ImageSize`'s valid range is a user error, surfaced
/// rather than clamped - the pins carry a `min` so the editor won't offer one.
#[derive(Debug, Clone)]
pub struct OpImageSizeFromComponentsDesc {
    pub label: Option<String>,
    pub width: InputPin<DtyInt>,
    pub height: InputPin<DtyInt>,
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
        let resolve = |from, name: &str| -> Result<u32> {
            let value = ctx.resolve_value(from)?;
            let Value::Int(component) = &value else {
                return Err(format!(
                    "image-size component pin fed by non-Int value {:?} (compiler bug)",
                    DataType::of_value(&value)
                )
                .into());
            };
            // The pin is a signed 64-bit `Int`, so it can hold values no image
            // dimension can; `ImageSize::new` only sees the ones that fit.
            u32::try_from(component.0).map_err(|_| {
                format!(
                    "image {name} is {}, which is not a valid dimension",
                    component.0
                )
                .into()
            })
        };
        let size = ImageSize::new(
            resolve(self.width.from, "width")?,
            resolve(self.height.from, "height")?,
        )?;
        Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
