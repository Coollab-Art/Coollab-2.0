use crate::prelude::*;
use values::prelude::{FloatValue, Value};

#[derive(Debug, Clone)]
pub struct OpAudioVolumeDesc {
    pub label: Option<String>,
    pub audio: InputPin<DtyBuffer>,
}

impl OpAudioVolumeDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

/// RMS (Root Mean Square) volume of a single-channel Buffer. Use PerChannel to
/// apply to multi-channel data. See `61-Volume Node and FloatNumber.md`.
/// The runtime op has no state beyond its desc, so it *is* the desc.
pub type OpAudioVolume = OpAudioVolumeDesc;

impl Operation for OpAudioVolumeDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Audio Volume")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Data::Buffer(samples) = ctx.resolve_data(self.audio.from)? else {
            return Err("Audio Volume node expects Buffer input".into());
        };

        let rms = if samples.is_empty() {
            0.0
        } else {
            let sum_of_squares: f32 = samples.iter().map(|&s| s * s).sum();
            (sum_of_squares / samples.len() as f32).sqrt()
        };

        Ok(vec![Data::Value(Value::Float(FloatValue(rms.into())))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
