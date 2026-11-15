use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFlatColorImage {
    pub label: Option<String>,
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpFlatColorImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let color = ctx.resolve(&self.color)?;
        let size = ctx.resolve(&self.size)?.0;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(ImageData::flat_color(
            ctx.output_key(0),
            color.r,
            color.g,
            color.b,
            color.a,
            size,
        ))]))
    }
}

impl OpTraits for OpFlatColorImage {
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
