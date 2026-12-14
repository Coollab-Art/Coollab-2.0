use crate::prelude::*;
use std::time::Duration;

/// The last `duration` of a column of samples taken at `sample_rate`, as many samples as it
/// spans, in F32: the samples before the column's first are silence. One column at a time: an
/// audio Table's columns each get their own (`HirAudioWindow`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpLastSamples {
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
    pub sample_rate: InputPin<DtyFrequency>,
    pub duration: Duration,
}

impl Execute for OpLastSamples {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.samples)?;
        let sample_rate_in_hertz = ctx.resolve(&self.sample_rate)?.0;
        let count = sample_count(self.duration, sample_rate_in_hertz);
        let samples = last_samples(buffer.elements::<f32>()?, count);
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), samples),
        )]))
    }
}

impl OpTraits for OpLastSamples {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}

/// How many samples `duration` spans at `sample_rate_in_hertz`, rounded to the nearest: none at
/// a rate that is not a positive number.
fn sample_count(duration: Duration, sample_rate_in_hertz: f64) -> usize {
    let count = (duration.as_secs_f64() * sample_rate_in_hertz).round();
    if count.is_finite() && count > 0.0 {
        count as usize
    } else {
        0
    }
}

/// The last `count` of `samples`, zeros before the first.
pub(super) fn last_samples(samples: &[f32], count: usize) -> Vec<f32> {
    let kept = samples.len().min(count);
    let mut window = vec![0.0; count - kept];
    window.extend_from_slice(samples.get(samples.len() - kept..).unwrap_or_default());
    window
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_longer_than_the_window_gives_its_last_samples() {
        assert_eq!(last_samples(&[1.0, 2.0, 3.0, 4.0], 2), [3.0, 4.0]);
    }

    #[test]
    fn a_column_shorter_than_the_window_is_padded_with_silence_at_the_front() {
        assert_eq!(last_samples(&[1.0, 2.0], 4), [0.0, 0.0, 1.0, 2.0]);
        assert_eq!(last_samples(&[], 3), [0.0; 3]);
    }

    #[test]
    fn the_window_spans_its_duration_at_the_rate() {
        assert_eq!(sample_count(Duration::from_millis(100), 48_000.0), 4800);
        assert_eq!(sample_count(Duration::from_millis(100), 0.0), 0);
        assert_eq!(sample_count(Duration::from_millis(100), f64::NAN), 0);
    }
}
