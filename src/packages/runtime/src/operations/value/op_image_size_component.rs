use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy)]
pub enum ImageSizeComponent {
    Width,
    Height,
}

#[derive(Debug, Clone)]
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
        let value = ctx.resolve_value(self.size.from)?;
        let Value::ImageSize(size) = &value else {
            return Err(format!(
                "size pin fed by non-ImageSize value {:?} (compiler bug)",
                DataType::of_value(&value)
            )
            .into());
        };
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
