use crate::operations::text::easing::staggered_ease_out_cubic;
use crate::operations::text::op_animate_text_fall::resolve_float;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpAnimateTextRotateDesc {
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

impl OpAnimateTextRotateDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.text.from,
            self.time.from,
            self.duration.from,
            self.delay_per_char.from,
            self.rotation_distance.from,
        ]
    }
}

pub type OpAnimateTextRotate = OpAnimateTextRotateDesc;

impl Operation for OpAnimateTextRotateDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Animate Text Rotate")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Value::RichText(rich_text) = ctx.resolve_value(self.text.from)? else {
            return Err("Animate-Text-Rotate expects a RichText input".into());
        };
        let time = resolve_float(ctx, &self.time, "time")?;
        let duration = resolve_float(ctx, &self.duration, "duration")?;
        let delay_per_char = resolve_float(ctx, &self.delay_per_char, "delay_per_char")?;
        let rotation_distance = resolve_float(ctx, &self.rotation_distance, "rotation_distance")?;

        let mut rich_text = rich_text.0;
        let mut char_index = 0;
        for rich_char in rich_text.iter_mut() {
            if rich_char.character.is_whitespace() {
                continue;
            }
            let ease = staggered_ease_out_cubic(time, duration, delay_per_char, char_index);

            let rotation_in_degrees = rotation_distance * (1.0 - ease);
            rich_char.rotation += rotation_in_degrees.to_radians();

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
