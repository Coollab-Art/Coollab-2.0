use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpImageSize {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
}

impl Execute for OpImageSize {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.image)?.size()?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::ImageSize(
            ImageSizeValue(size),
        ))]))
    }
}

impl OpTraits for OpImageSize {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
