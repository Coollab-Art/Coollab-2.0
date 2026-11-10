use crate::operations::text::easing::animate_staggered;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAnimateTextScale {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    /// Time in seconds.
    pub time: InputPin<DtyFloat>,
    /// How long each character's scaling lasts, in seconds.
    pub duration: InputPin<DtyFloat>,
    pub delay_per_char: InputPin<DtyFloat>,
    pub start_scale: InputPin<DtyFloat>,
    pub end_scale: InputPin<DtyFloat>,
}

impl Execute for OpAnimateTextScale {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let rich_text = ctx.resolve(&self.text)?;
        let time = ctx.resolve(&self.time)?.0 as f32;
        let duration = ctx.resolve(&self.duration)?.0 as f32;
        let delay_per_char = ctx.resolve(&self.delay_per_char)?.0 as f32;
        let start_scale = ctx.resolve(&self.start_scale)?.0 as f32;
        let end_scale = ctx.resolve(&self.end_scale)?.0 as f32;

        let mut rich_text = rich_text.0;
        animate_staggered(
            &mut rich_text,
            time,
            duration,
            delay_per_char,
            |rich_char, ease| {
                // Multiplicative (uniform, about the glyph center at draw
                // time), so chained scale animations compose.
                let current_scale = start_scale + (end_scale - start_scale) * ease;
                rich_char.scale[0] *= current_scale;
                rich_char.scale[1] *= current_scale;
            },
        );

        Ok(OpOutput::Ready(vec![Data::Value(Value::RichText(
            RichTextValue(rich_text),
        ))]))
    }
}

impl OpTraits for OpAnimateTextScale {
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
