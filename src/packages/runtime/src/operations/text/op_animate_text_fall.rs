use crate::operations::text::easing::staggered_ease_out_cubic;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpAnimateTextFallDesc {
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

impl OpAnimateTextFallDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.text.from,
            self.time.from,
            self.duration.from,
            self.delay_per_char.from,
            self.fall_distance.from,
        ]
    }
}

pub type OpAnimateTextFall = OpAnimateTextFallDesc;

impl Operation for OpAnimateTextFallDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Animate Text Fall")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Value::RichText(rich_text) = ctx.resolve_value(self.text.from)? else {
            return Err(user_error!("Animate-Text-Fall expects a RichText input"));
        };
        let time = resolve_float(ctx, &self.time, "time")?;
        let duration = resolve_float(ctx, &self.duration, "duration")?;
        let delay_per_char = resolve_float(ctx, &self.delay_per_char, "delay_per_char")?;
        let fall_distance = resolve_float(ctx, &self.fall_distance, "fall_distance")?;

        let mut rich_text = rich_text.0;
        // Whitespace is skipped for index counting so the stagger stays
        // visually consistent across spaces.
        let mut char_index = 0;
        for rich_char in rich_text.iter_mut() {
            if rich_char.character.is_whitespace() {
                continue;
            }
            let ease = staggered_ease_out_cubic(time, duration, delay_per_char, char_index);

            // Y offset: starts at -fall_distance (above the final position,
            // Y-down), eases to 0.
            rich_char.translation[1] += -fall_distance * (1.0 - ease);
            // Fade-in tied to the same progress.
            rich_char.color[3] *= ease;

            char_index += 1;
        }

        Ok(vec![Data::Value(Value::RichText(RichTextValue(rich_text)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

/// Resolves a Float pin to `f32`, naming the pin in the error.
pub(crate) fn resolve_float(
    ctx: &GpuContext,
    pin: &InputPin<DtyFloat>,
    pin_name: &str,
) -> Result<f32> {
    let Value::Float(value) = ctx.resolve_value(pin.from)? else {
        return Err(internal_error!(
            "{pin_name} pin fed by a non-float value (compiler bug)"
        ));
    };
    Ok(value.0 as f32)
}
