use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpAnimateTextFallDesc {
    pub label: Option<String>,
    pub text: InputPin<crate::prelude::Data>, // Should be RichText
    pub time: InputPin<f32>,
    pub delay_per_char: InputPin<f32>,
    pub fall_distance: InputPin<f32>,
}

impl OpAnimateTextFallDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.text.from,
            self.time.from,
            self.delay_per_char.from,
            self.fall_distance.from,
        ]
    }
}

#[derive(Debug)]
pub struct OpAnimateTextFall {
    desc: OpAnimateTextFallDesc,
}

impl OpAnimateTextFall {
    pub fn new(desc: &OpAnimateTextFallDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

impl Operation for OpAnimateTextFall {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("AnimateTextFall")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let time_value = ctx.resolve_value(self.desc.time.from)?;
        let delay_value = ctx.resolve_value(self.desc.delay_per_char.from)?;
        let distance_value = ctx.resolve_value(self.desc.fall_distance.from)?;

        let mut rich_text = match text_value {
            Value::RichText(rt) => rt.0,
            _ => return Err("OpAnimateTextFall: Expected RichText input".into()),
        };

        let time = match time_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextFall: Expected Float input for time".into()),
        };

        let delay_per_char = match delay_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextFall: Expected Float input for delay_per_char".into()),
        };

        let fall_distance = match distance_value {
            Value::Float(f) => f.0,
            _ => return Err("OpAnimateTextFall: Expected Float input for fall_distance".into()),
        };

        // Animation duration in seconds for each character's fall.
        let fall_duration = 1.0;

        // Apply per-character animation: each letter falls from above into its
        // final position. Non-visible characters (whitespace) are skipped for
        // index counting so the delay stays visually consistent.
        let mut char_idx = 0;

        for rc in rich_text.iter_mut() {
            if rc.character.is_whitespace() {
                continue;
            }

            // Each character starts its fall `char_idx * delay_per_char` seconds
            // after the global time origin.
            let local_t = time - (char_idx as f32) * delay_per_char;

            // Clamp progress to [0, 1]. Before local_t reaches 0 the character
            // hasn't started falling yet (progress = 0 → fully offset). Once
            // local_t >= fall_duration it has settled (progress = 1 → offset = 0).
            let progress = if fall_duration > 0.0 {
                (local_t / fall_duration).clamp(0.0, 1.0)
            } else {
                if local_t >= 0.0 { 1.0 } else { 0.0 }
            };

            // Smooth ease-out cubic: fast at start, decelerates to a stop.
            // Monotonically increasing, no overshoot → no trembling.
            let t1 = 1.0 - progress;
            let ease = 1.0 - t1 * t1 * t1;

            // Y offset: starts at -fall_distance (above final pos), eases to 0.
            let y_offset = -fall_distance * (1.0 - ease);

            rc.translation[1] += y_offset;

            // Fade-in tied to the same progress.
            rc.color[3] *= ease;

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
