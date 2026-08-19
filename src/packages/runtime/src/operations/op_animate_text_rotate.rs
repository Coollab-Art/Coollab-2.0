use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpAnimateTextRotateDesc {
    pub label: Option<String>,
    pub text: InputPin<crate::prelude::Data>, // Should be RichText
    pub time: InputPin<f32>,
    pub duration: InputPin<f32>,
    pub delay_per_char: InputPin<f32>,
    pub rotation_distance: InputPin<f32>,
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

#[derive(Debug)]
pub struct OpAnimateTextRotate {
    desc: OpAnimateTextRotateDesc,
}

impl OpAnimateTextRotate {
    pub fn new(desc: &OpAnimateTextRotateDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

impl Operation for OpAnimateTextRotate {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("AnimateTextRotate")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let time_value = ctx.resolve_value(self.desc.time.from)?;
        let duration_value = ctx.resolve_value(self.desc.duration.from)?;
        let delay_value = ctx.resolve_value(self.desc.delay_per_char.from)?;
        let distance_value = ctx.resolve_value(self.desc.rotation_distance.from)?;

        let mut rich_text = match text_value {
            Value::RichText(rt) => rt.0,
            _ => return Err("OpAnimateTextRotate: Expected RichText input".into()),
        };

        let time = match time_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextRotate: Expected Float input for time".into()),
        };

        let duration = match duration_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextRotate: Expected Float input for duration".into()),
        };

        let delay_per_char = match delay_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextRotate: Expected Float input for delay_per_char".into()),
        };

        let rotation_distance = match distance_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextRotate: Expected Float input for rotation_distance".into()),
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

            // Rotation starts at rotation_distance and eases to 0
            let rotation_deg = rotation_distance * (1.0 - ease);
            let deg_to_rad = std::f32::consts::PI / 180.0;
            
            rc.rotation += rotation_deg * deg_to_rad;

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
