use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy, Hash)]
pub enum ImageSizeComponent {
    Width,
    Height,
}

#[derive(Debug, Clone, Hash)]
pub struct OpImageSizeComponentDesc {
    pub label: Option<String>,
    pub component: ImageSizeComponent,
    pub size: InputPin<DtyImageSize>,
}

impl OpImageSizeComponentDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

pub type OpImageSizeComponent = OpImageSizeComponentDesc;

impl Operation for OpImageSizeComponentDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(match self.component {
            ImageSizeComponent::Width => "Width",
            ImageSizeComponent::Height => "Height",
        })
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let size = ctx.resolve(&self.size)?;
        let component = match self.component {
            ImageSizeComponent::Width => size.0.width(),
            ImageSizeComponent::Height => size.0.height(),
        };
        Ok(vec![Data::Value(Value::Int(IntValue(component.into())))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
