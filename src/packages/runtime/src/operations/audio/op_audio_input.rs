use crate::prelude::*;
use slots::ChannelRole;
use slots::prelude::{FrequencyValue, Value};
use std::time::Duration;

/// Reads from the runtime's active `AudioCapture` and outputs a channel
/// Table of its recent samples: one `Buffer<Number>` in F32 per channel of
/// `channels`, in order, then the sample rate. No input pins: it reads the
/// audio device ambiently, keyed by the capture's version
/// (`KeyKind::AudioCapture`). See `56-ISF Audio.md`.
// TODO(Time) a paused preview still hears the device, read at each render: sampled at the step,
// a pause would freeze it as it freezes the state (`Time.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAudioInput {
    /// The Table's channel layout, fixed when compiling: the device's
    /// channels are laid out onto it (`device_channels_to_columns`).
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
                        self.sample_rate_in_hertz_of(count),
                    ),
                    None => (raw, f64::from(capture.sample_rate_in_hertz())),
                }
            }
            // No audio device: silence.
            None => {
                let count = self.output_sample_count.unwrap_or(SILENT_SAMPLE_COUNT);
                (
                    vec![vec![0.0; count as usize]],
                    self.sample_rate_in_hertz_of(count),
                )
            }
        };
        let mut outputs: Vec<Data> =
            device_channels_to_columns(device_channels, &self.channels, ctx.output_key(0))
                .into_iter()
                .map(Data::Buffer)
                .collect();
        outputs.push(Data::Value(Value::Frequency(FrequencyValue(
            sample_rate_in_hertz,
        ))));
        Ok(ExecuteOutcome::Ready(outputs))
    }
}

impl OpAudioInput {
    /// The rate of `sample_count` samples spread over the input duration.
    fn sample_rate_in_hertz_of(&self, sample_count: u32) -> f64 {
        f64::from(sample_count) / self.input_duration.as_secs_f64()
    }
}

impl OpTraits for OpAudioInput {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::AudioCapture),
        audio_input_duration: |op| Some(op.input_duration),
        unsupported: || None,
    };
}

/// The device's channels as one column of one length per channel of
/// `columns`, each the device channel its role names (`device_channel_of`):
/// a mono device feeds every column, as a mono source played on speakers
/// does; otherwise a column is silent where the device has no such channel,
/// and the device's channels no column names are left out. Each column's key
/// is derived from `key`, its device channel's.
fn device_channels_to_columns(
    device_channels: Vec<Vec<f32>>,
    columns: &[ChannelRole],
    key: Key,
) -> Vec<BufferData> {
    let sample_count = device_channels.first().map_or(0, Vec::len);
    // Each shared by every column reading it.
    let device_channels: Vec<BufferData> = device_channels
        .into_iter()
        .enumerate()
        .map(|(index, samples)| BufferData::from_cpu(Key::of(&(key, index)), samples))
        .collect();
    if let [mono] = device_channels.as_slice() {
        return vec![mono.clone(); columns.len()];
    }
    columns
        .iter()
        .map(|&column| {
            device_channels
                .get(device_channel_of(column))
                .cloned()
                .unwrap_or_else(|| {
                    BufferData::from_cpu(Key::of(&(key, "silence")), vec![0.0_f32; sample_count])
                })
        })
        .collect()
}

/// The index of the device channel feeding `role`, in the usual interleaved
/// order of a 5.1 layout (left, right, centre, LFE, surround left, surround
/// right), whose first two are a stereo device's.
fn device_channel_of(role: ChannelRole) -> usize {
    match role {
        ChannelRole::Left => 0,
        ChannelRole::Right => 1,
        ChannelRole::Center => 2,
        ChannelRole::LowFrequencyEffects => 3,
        ChannelRole::SurroundLeft => 4,
        ChannelRole::SurroundRight => 5,
        ChannelRole::Numbered(index) => usize::from(index),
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

// TODO(Audio) maybe this should be done by another generic HirNode ? We would have the averaging downsampler, and the max downsampler for FFT
// This way we would benefit from the single->multi channel conversion of HirNodes automatically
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

    /// `device_channels_to_columns`, each column's samples read back.
    fn columns_of(device_channels: Vec<Vec<f32>>, columns: &[ChannelRole]) -> Vec<Vec<f32>> {
        device_channels_to_columns(device_channels, columns, Key::of(&0u8))
            .iter()
            .map(|column| column.elements::<f32>().unwrap().to_vec())
            .collect()
    }

    #[test]
    fn a_mono_device_feeds_every_column() {
        let columns = columns_of(vec![vec![0.5; 3]], &[ChannelRole::Left, ChannelRole::Right]);
        assert_eq!(columns, [vec![0.5; 3], vec![0.5; 3]]);
    }

    /// A stereo device under a centre column: the centre is silent, as long
    /// as the others. Under a right column alone, the left is left out.
    #[test]
    fn a_column_the_device_has_no_channel_for_is_silent() {
        let stereo = vec![vec![0.25; 2], vec![0.75; 2]];
        let surround = [ChannelRole::Left, ChannelRole::Right, ChannelRole::Center];
        let columns = columns_of(stereo.clone(), &surround);
        assert_eq!(columns, [vec![0.25; 2], vec![0.75; 2], vec![0.0; 2]]);
        assert_eq!(columns_of(stereo, &[ChannelRole::Right]), [vec![0.75; 2]]);
    }

    /// A column takes the device channel its role names, whatever its own
    /// place in the Table.
    #[test]
    fn a_column_reads_the_device_channel_of_its_role() {
        let device: Vec<Vec<f32>> = (0..4).map(|channel| vec![channel as f32; 1]).collect();
        let columns = [
            ChannelRole::LowFrequencyEffects,
            ChannelRole::Left,
            ChannelRole::Numbered(2),
        ];
        assert_eq!(
            columns_of(device, &columns),
            [vec![3.0], vec![0.0], vec![2.0]]
        );
    }
}
