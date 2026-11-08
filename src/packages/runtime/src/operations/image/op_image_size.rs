use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value};

#[derive(Debug, Clone, Hash)]
pub struct OpImageSize {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
}

impl OpImageSize {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.image.from]
    }
}

impl Execute for OpImageSize {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ImageSize")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let size = ctx.resolve(&self.image)?.size()?;
        Ok(OpOutput::Ready(vec![Data::Value(Value::ImageSize(
            ImageSizeValue(size),
        ))]))
    }
}
