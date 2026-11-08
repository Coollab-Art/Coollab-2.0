use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy, Hash)]
pub enum ImageSizeComponent {
    Width,
    Height,
}

#[derive(Debug, Clone, Hash)]
pub struct OpImageSizeComponent {
    pub label: Option<String>,
    pub component: ImageSizeComponent,
    pub size: InputPin<DtyImageSize>,
}

impl OpImageSizeComponent {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

impl Execute for OpImageSizeComponent {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(match self.component {
            ImageSizeComponent::Width => "Width",
            ImageSizeComponent::Height => "Height",
        })
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let size = ctx.resolve(&self.size)?;
        let component = match self.component {
            ImageSizeComponent::Width => size.0.width(),
            ImageSizeComponent::Height => size.0.height(),
        };
        Ok(OpOutput::Ready(vec![Data::Value(Value::Int(IntValue(
            component.into(),
        )))]))
    }
}
