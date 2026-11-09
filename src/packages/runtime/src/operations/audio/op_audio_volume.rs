use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// RMS (Root Mean Square) volume of a single-channel Buffer. Use PerChannel to
/// apply to multi-channel data. See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpAudioVolume {
    pub label: Option<String>,
    pub audio: InputPin<DtyBuffer>,
}

impl OpAudioVolume {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

impl Execute for OpAudioVolume {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Audio Volume")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let samples = ctx.resolve(&self.audio)?;

        let rms = if samples.is_empty() {
            0.0
        } else {
            let sum_of_squares: f32 = samples.iter().map(|&sample| sample * sample).sum();
            (sum_of_squares / samples.len() as f32).sqrt()
        };

        Ok(OpOutput::Ready(vec![Data::Value(Value::Float(
            FloatValue(rms.into()),
        ))]))
    }
}
