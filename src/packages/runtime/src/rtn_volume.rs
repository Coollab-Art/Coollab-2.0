use crate::prelude::*;

/// Computes the RMS (Root Mean Square) volume of a single-channel Buffer.
/// Accepts Buffer, returns FloatNumber. Use PerChannel to apply to multi-channel data.
/// See `Volume Node and FloatNumber.md`.
#[derive(Debug)]
pub struct RtnVolume {
    label: String,
    input_node_idx: RuntimeNodeIndex,
}

impl RtnVolume {
    pub fn new(desc: &RtnVolumeDesc) -> Self {
        Self {
            label: desc.label.clone().unwrap_or_else(|| "Volume".into()),
            input_node_idx: desc.input_node,
        }
    }
}

impl RuntimeNode for RtnVolume {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let input = ctx.node_outputs[self.input_node_idx.0]
            .as_ref()
            .ok_or("Volume node: input node has no output")?;

        let samples = match &input.data {
            RuntimeData::Buffer(samples) => samples,
            other => {
                return Err(
                    format!("Volume node expects Buffer input, got {other:?}").into(),
                )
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

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::DependsOn(
            ctx.node_version(&self.input_node_idx),
        ))
    }
}
