use crate::prelude::*;

/// RMS (Root Mean Square) volume of a single-channel Buffer. Use PerChannel to apply to multi-channel data.
/// See `61-Volume Node and FloatNumber.md`.
#[derive(Debug)]
pub struct RtnAudioVolume {
    label: String,
}

impl RtnAudioVolume {
    pub fn new(desc: &RtnAudioVolumeDesc) -> Self {
        Self {
            label: desc.label.clone().unwrap_or_else(|| "Audio Volume".into()),
        }
    }
}

impl RuntimeNode for RtnAudioVolume {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(
        &mut self,
        inputs: &[&VersionedRuntimeData],
        _ctx: &mut ExecutionContext,
    ) -> Result<RuntimeData> {
        let samples = match &inputs[0].data {
            RuntimeData::Buffer(samples) => samples,
            other => {
                return Err(format!("Audio Volume node expects Buffer input, got {other:?}").into())
            }
        };

        let rms = if samples.is_empty() {
            0.0
        } else {
            let sum_of_squares: f32 = samples.iter().map(|&s| s * s).sum();
            (sum_of_squares / samples.len() as f32).sqrt()
        };

        Ok(RuntimeData::FloatNumber(rms))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(
        &self,
        inputs: &[&VersionedRuntimeData],
        _ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        Ok(NodeVersion::DependsOn(inputs[0].version))
    }
}
