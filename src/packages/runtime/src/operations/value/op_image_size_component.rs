use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy, Hash)]
pub enum ImageSizeComponent {
    Width,
    Height,
}

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpImageSizeComponent {
    pub label: Option<String>,
    pub component: ImageSizeComponent,
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpImageSizeComponent {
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

impl OpTraits for OpImageSizeComponent {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        audio_input_duration: |_| None,
    };
}
