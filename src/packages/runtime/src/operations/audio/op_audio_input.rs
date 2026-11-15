use crate::audio::MultiChannelBufferData;
use crate::prelude::*;
use std::time::Duration;

/// Reads from the runtime's active `AudioCapture` and outputs a
/// `MultiChannelBufferData` of recent samples. No input pins: it reads the
/// audio device ambiently, keyed by the capture's version
/// (`KeyKind::AudioCapture`). See `56-ISF Audio.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAudioInput {
    pub label: Option<String>,
    pub input_duration: Duration,
    pub output_sample_count: Option<u32>,
}

/// How long the silence is, with no audio device and no sample count asked.
const SILENT_SAMPLE_COUNT: u32 = 256;

impl Execute for OpAudioInput {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let channels: Vec<Vec<f32>> = match &ctx.shared.audio_capture {
            Some(capture) => {
                let raw = capture.latest_samples(self.input_duration);
                match self.output_sample_count {
                    Some(count) => downsample_channels(&raw, count as usize),
                    None => raw,
                }
            }
            None => {
                let count = self.output_sample_count.unwrap_or(SILENT_SAMPLE_COUNT);
                // No audio device: produce silence
                vec![vec![0.0; count as usize]]
            }
        };

        let channels: Vec<Arc<Vec<f32>>> = channels.into_iter().map(Arc::new).collect();
        Ok(ExecuteOutcome::Ready(vec![Data::MultiChannelBuffer(
            MultiChannelBufferData::new(channels)?,
        )]))
    }
}

impl OpTraits for OpAudioInput {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::AudioCapture,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |op| Some(op.input_duration),
        unsupported: || None,
    };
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
    (0..target_count)
        .map(|target_index| {
            let start = target_index * source_count / target_count;
            let end = (target_index + 1) * source_count / target_count;
            let sum: f32 = samples.iter().take(end).skip(start).sum();
            sum / (end - start) as f32
        })
        .collect()
}
