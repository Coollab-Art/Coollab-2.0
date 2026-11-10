use crate::operations::text::easing::animate_staggered;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAnimateTextRotate {
    pub label: Option<String>,
    pub text: InputPin<DtyRichText>,
    /// Time in seconds.
    pub time: InputPin<DtyFloat>,
    /// How long each character's rotation lasts, in seconds.
    pub duration: InputPin<DtyFloat>,
    pub delay_per_char: InputPin<DtyFloat>,
    /// The starting rotation, in degrees; eases to 0. Applied about each
    /// glyph's own center at draw time (per-letter spin, not whole-text
    /// rotation).
    pub rotation_distance: InputPin<DtyFloat>,
}

impl Execute for OpAnimateTextRotate {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let rich_text = ctx.resolve(&self.text)?;
        let time = ctx.resolve(&self.time)?.0 as f32;
        let duration = ctx.resolve(&self.duration)?.0 as f32;
        let delay_per_char = ctx.resolve(&self.delay_per_char)?.0 as f32;
        let rotation_distance = ctx.resolve(&self.rotation_distance)?.0 as f32;

        let mut rich_text = rich_text.0;
        animate_staggered(
            &mut rich_text,
            time,
            duration,
            delay_per_char,
            |rich_char, ease| {
                let rotation_in_degrees = rotation_distance * (1.0 - ease);
                rich_char.rotation += rotation_in_degrees.to_radians();
            },
        );

        Ok(OpOutput::Ready(vec![Data::Value(Value::RichText(
            RichTextValue(rich_text),
        ))]))
    }
}

impl OpTraits for OpAnimateTextRotate {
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
