use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpImageSize {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
}

impl Execute for OpImageSize {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let size = ctx.resolve(&self.image)?.size()?;
        Ok(OpOutput::Ready(vec![Data::Value(Value::ImageSize(
            ImageSizeValue(size),
        ))]))
    }
}
