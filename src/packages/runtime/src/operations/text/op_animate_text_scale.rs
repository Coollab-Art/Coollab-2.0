use crate::operations::text::easing::staggered_ease_out_cubic;
use crate::operations::text::op_animate_text_fall::resolve_float;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpAnimateTextScaleDesc {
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

impl OpAnimateTextScaleDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.text.from,
            self.time.from,
            self.duration.from,
            self.delay_per_char.from,
            self.start_scale.from,
            self.end_scale.from,
        ]
    }
}

pub type OpAnimateTextScale = OpAnimateTextScaleDesc;

impl Operation for OpAnimateTextScaleDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Animate Text Scale")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Value::RichText(rich_text) = ctx.resolve_value(self.text.from)? else {
            return Err("Animate-Text-Scale expects a RichText input".into());
        };
        let time = resolve_float(ctx, &self.time, "time")?;
        let duration = resolve_float(ctx, &self.duration, "duration")?;
        let delay_per_char = resolve_float(ctx, &self.delay_per_char, "delay_per_char")?;
        let start_scale = resolve_float(ctx, &self.start_scale, "start_scale")?;
        let end_scale = resolve_float(ctx, &self.end_scale, "end_scale")?;

        let mut rich_text = rich_text.0;
        let mut char_index = 0;
        for rich_char in rich_text.iter_mut() {
            if rich_char.character.is_whitespace() {
                continue;
            }
            let ease = staggered_ease_out_cubic(time, duration, delay_per_char, char_index);

            // Multiplicative (uniform, about the glyph center at draw time), so
            // chained scale animations compose.
            let current_scale = start_scale + (end_scale - start_scale) * ease;
            rich_char.scale[0] *= current_scale;
            rich_char.scale[1] *= current_scale;

            char_index += 1;
        }

        Ok(vec![Data::Value(Value::RichText(RichTextValue(
            rich_text,
        )))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
