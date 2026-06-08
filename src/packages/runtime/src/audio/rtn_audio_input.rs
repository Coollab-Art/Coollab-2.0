use super::MultiChannelBufferData;
use crate::prelude::*;
use std::time::Duration;

/// Runtime materialization of `RtnAudioInputDesc`. Reads from the runtime's
/// active `AudioCapture` and outputs a `MultiChannelBufferData` of recent
/// samples. See `56-ISF Audio.md`.
#[derive(Debug)]
pub struct RtnAudioInput {
    label: String,
    input_duration: Duration,
    /// How many samples to output. When smaller than the input window, samples are averaged.
    /// None means output all samples from the input window
    output_sample_count: Option<u32>,
}

impl RtnAudioInput {
    pub fn new(desc: &RtnAudioInputDesc) -> Self {
        Self {
            label: desc.label.clone().unwrap_or_else(|| "AudioInput".into()),
            input_duration: desc.input_duration,
            output_sample_count: desc.output_sample_count,
        }
    }
}

impl RuntimeNode for RtnAudioInput {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(
        &mut self,
        _inputs: &[&VersionedRuntimeData],
        ctx: &mut ExecutionContext,
    ) -> Result<RuntimeData> {
        let channels: Vec<Vec<f32>> = match &ctx.audio_capture {
            Some(capture) => {
                let raw = capture.latest_samples(self.input_duration);
                match self.output_sample_count {
                    Some(count) => downsample_channels(&raw, count as usize),
                    None => raw,
                }
            }
            None => {
                let count = self.output_sample_count.unwrap_or(256);
                // No audio device: produce silence
                vec![vec![0.0; count as usize]]
            }
        };

        let channels: Vec<Arc<Vec<f32>>> = channels.into_iter().map(Arc::new).collect();
        Ok(RuntimeData::MultiChannelBuffer(
            MultiChannelBufferData::new(channels),
        ))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(
        &self,
        _inputs: &[&VersionedRuntimeData],
        _ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        Ok(NodeVersion::AlwaysChanges) // TODO(Audio) check if audio has actually changed (eg time is paused and audio is therefore paused too, or no input, or file has ended)
    }
}

/// Downsample each channel to the target count by averaging groups of consecutive samples.
/// Matches the VVISFKit reference implementation for audio waveform downsampling.
fn downsample_channels(channels: &[Vec<f32>], target_count: usize) -> Vec<Vec<f32>> {
    channels
        .iter()
        .map(|channel| downsample(channel, target_count))
        .collect()
}

// TODO(Audio) maybe this should be done by another generic node ? We would have the averaging downsampler, and the max downsampler for FFT
// This way we would benefit from the single->multi channel conversion of nodes automatically
// And some compilers could decide to skip that step, or use another kind of downsampler
fn downsample(samples: &[f32], target_count: usize) -> Vec<f32> {
    if samples.is_empty() || target_count == 0 {
        return vec![0.0; target_count];
    }
    if samples.len() <= target_count {
        // Fill with zeros on the **left**
        let mut result = vec![0.0; target_count - samples.len()];
        result.extend_from_slice(samples);
        return result;
    }
    let source_count = samples.len();
    let mut result = Vec::with_capacity(target_count);
    for i in 0..target_count {
        let start = i * source_count / target_count;
        let end = (i + 1) * source_count / target_count;
        let sum: f32 = samples[start..end].iter().sum();
        result.push(sum / (end - start) as f32);
    }
    result
}
