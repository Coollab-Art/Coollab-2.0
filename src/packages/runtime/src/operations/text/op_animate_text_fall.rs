use crate::operations::text::easing::animate_staggered;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAnimateTextFall {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    /// Time in seconds.
    pub time: InputPin<DtyFloat>,
    /// How long each character's fall lasts, in seconds.
    pub duration: InputPin<DtyFloat>,
    pub delay_per_char: InputPin<DtyFloat>,
    /// How far above its final position each character starts, in pixels.
    pub fall_distance: InputPin<DtyFloat>,
}

impl Execute for OpAnimateTextFall {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let rich_text = ctx.resolve(&self.text)?;
        let time = ctx.resolve(&self.time)?.0 as f32;
        let duration = ctx.resolve(&self.duration)?.0 as f32;
        let delay_per_char = ctx.resolve(&self.delay_per_char)?.0 as f32;
        let fall_distance = ctx.resolve(&self.fall_distance)?.0 as f32;

        let mut rich_text = rich_text.0;
        animate_staggered(
            &mut rich_text,
            time,
            duration,
            delay_per_char,
            |rich_char, ease| {
                // Y offset: starts at -fall_distance (above the final position,
                // Y-down), eases to 0.
                rich_char.translation[1] += -fall_distance * (1.0 - ease);
                // Fade-in tied to the same progress.
                rich_char.color[3] *= ease;
            },
        );

        Ok(OpOutput::Ready(vec![Data::Value(Value::RichText(
            RichTextValue(rich_text),
        ))]))
    }
}

impl OpTraits for OpAnimateTextFall {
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
