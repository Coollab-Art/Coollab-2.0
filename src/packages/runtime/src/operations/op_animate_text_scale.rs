use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpAnimateTextScaleDesc {
    pub label: Option<String>,
    pub text: InputPin<crate::prelude::Data>, // Should be RichText
    pub time: InputPin<f32>,
    pub duration: InputPin<f32>,
    pub delay_per_char: InputPin<f32>,
    pub start_scale: InputPin<f32>,
    pub end_scale: InputPin<f32>,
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

#[derive(Debug)]
pub struct OpAnimateTextScale {
    desc: OpAnimateTextScaleDesc,
}

impl OpAnimateTextScale {
    pub fn new(desc: &OpAnimateTextScaleDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

impl Operation for OpAnimateTextScale {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("AnimateTextScale")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let time_value = ctx.resolve_value(self.desc.time.from)?;
        let duration_value = ctx.resolve_value(self.desc.duration.from)?;
        let delay_value = ctx.resolve_value(self.desc.delay_per_char.from)?;
        let start_scale_value = ctx.resolve_value(self.desc.start_scale.from)?;
        let end_scale_value = ctx.resolve_value(self.desc.end_scale.from)?;

        let mut rich_text = match text_value {
            Value::RichText(rt) => rt.0,
            _ => return Err("OpAnimateTextScale: Expected RichText input".into()),
        };

        let time = match time_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextScale: Expected Float input for time".into()),
        };

        let duration = match duration_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextScale: Expected Float input for duration".into()),
        };

        let delay_per_char = match delay_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextScale: Expected Float input for delay_per_char".into()),
        };

        let start_scale = match start_scale_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextScale: Expected Float input for start_scale".into()),
        };

        let end_scale = match end_scale_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextScale: Expected Float input for end_scale".into()),
        };

        let mut char_idx = 0;

        for rc in rich_text.iter_mut() {
            if rc.character.is_whitespace() {
                continue;
            }

            let local_t = time - (char_idx as f32) * delay_per_char;
            
            let progress = if duration > 0.0 {
                (local_t / duration).clamp(0.0, 1.0)
            } else {
                if local_t >= 0.0 { 1.0 } else { 0.0 }
            };

            // Smooth ease-out cubic
            let t1 = 1.0 - progress;
            let ease = 1.0 - t1 * t1 * t1;

            // Scale interpolates between start_scale and end_scale based on ease
            let current_scale = start_scale + (end_scale - start_scale) * ease;
            
            // Multiply the existing scale with the current_scale
            rc.scale[0] *= current_scale;
            rc.scale[1] *= current_scale;

            char_idx += 1;
        }

        Ok(Data::Value(Value::RichText(RichTextValue(rich_text))))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
