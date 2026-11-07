use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value};

#[derive(Debug, Clone, Hash)]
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
        let size = ctx.resolve(&self.image)?.size()?;
        Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
    }
}
