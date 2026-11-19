use crate::prelude::*;
use slots::ChannelRole;
use slots::prelude::{FrequencyValue, Value};
use std::time::Duration;

/// Reads from the runtime's active `AudioCapture` and outputs a channel
/// Table of its recent samples: one `Buffer<Number>` in F32 per channel of
/// `channels`, in order, then the sample rate. No input pins: it reads the
/// audio device ambiently, keyed by the capture's version
/// (`KeyKind::AudioCapture`). See `56-ISF Audio.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAudioInput {
    pub label: Option<String>,
    /// The Table's channel layout, fixed when compiling: the device's
    /// channels are laid out onto it (`lay_out`).
    pub channels: Vec<ChannelRole>,
    pub input_duration: Duration,
    pub output_sample_count: Option<u32>,
}

/// How long the silence is, with no audio device and no sample count asked.
const SILENT_SAMPLE_COUNT: u32 = 256;

impl Execute for OpAudioInput {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let (device_channels, sample_rate_in_hertz) = match &ctx.shared.audio_capture {
            Some(capture) => {
                let raw = capture.latest_samples(self.input_duration);
                match self.output_sample_count {
                    Some(count) => (
                        downsample_channels(&raw, count as usize),
                        self.rate_of(count),
                    ),
                    None => (raw, f64::from(capture.sample_rate_in_hertz())),
                }
            }
            // No audio device: silence.
            None => {
                let count = self.output_sample_count.unwrap_or(SILENT_SAMPLE_COUNT);
                (vec![vec![0.0; count as usize]], self.rate_of(count))
            }
        };
        let mut outputs: Vec<Data> = lay_out(device_channels, self.channels.len())
            .into_iter()
            .map(|column| Data::Buffer(BufferData::new(column)))
            .collect();
        outputs.push(Data::Value(Value::Frequency(FrequencyValue(
            sample_rate_in_hertz,
        ))));
        Ok(ExecuteOutcome::Ready(outputs))
    }
}

impl OpAudioInput {
    /// The rate of `sample_count` samples spread over the input duration.
    fn rate_of(&self, sample_count: u32) -> f64 {
        f64::from(sample_count) / self.input_duration.as_secs_f64()
    }
}

impl OpTraits for OpAudioInput {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::AudioCapture),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |op| Some(op.input_duration),
        unsupported: || None,
    };
}

/// The device's channels as `column_count` columns of one length: a mono
/// device feeds every column, as a mono source played on speakers does;
/// otherwise column N is the device's channel N, silent where the device has
/// none, and the device's channels past the last column are left out.
fn lay_out(device_channels: Vec<Vec<f32>>, column_count: usize) -> Vec<Vec<f32>> {
    let sample_count = device_channels.first().map_or(0, Vec::len);
    if let [mono] = device_channels.as_slice() {
        return vec![mono.clone(); column_count];
    }
    let mut device_channels = device_channels.into_iter();
    (0..column_count)
        .map(|_| {
            device_channels
                .next()
                .unwrap_or_else(|| vec![0.0; sample_count])
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mono_device_feeds_every_column() {
        let columns = lay_out(vec![vec![0.5; 3]], 2);
        assert_eq!(columns, [vec![0.5; 3], vec![0.5; 3]]);
    }

    /// A stereo device on a 3-column layout: the third column is silent,
    /// as long as the others. On a 1-column layout, the right is left out.
    #[test]
    fn a_column_the_device_has_no_channel_for_is_silent() {
        let stereo = vec![vec![0.25; 2], vec![0.75; 2]];
        let columns = lay_out(stereo.clone(), 3);
        assert_eq!(columns, [vec![0.25; 2], vec![0.75; 2], vec![0.0; 2]]);
        assert_eq!(lay_out(stereo, 1), [vec![0.25; 2]]);
    }
}
