use crate::prelude::*;

/// A column of samples brought down to `count`, each standing for a run of consecutive ones as
/// `mode` says, in F32. A column of fewer samples is padded with zeros at the front, as audio
/// before its first sample is silence. One column at a time: a Table's columns each get their
/// own (`HirForEachColumn`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDownsample {
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
    pub count: u32,
    pub mode: DownsampleMode,
}

/// What a sample stands for of the run it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DownsampleMode {
    /// Their mean: a waveform, as the ISF reference shows one.
    Average,
    /// The largest: a spectrum, whose peaks a mean would flatten.
    Max,
}

impl Execute for OpDownsample {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.samples)?;
        let samples = downsample(buffer.elements::<f32>()?, self.count as usize, self.mode);
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), samples),
        )]))
    }
}

impl OpTraits for OpDownsample {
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

/// `samples` brought down to `count`, as [`OpDownsample`] says: the runs are as even as `count`
/// divides them.
fn downsample(samples: &[f32], count: usize, mode: DownsampleMode) -> Vec<f32> {
    if samples.len() <= count {
        let mut padded = vec![0.0; count - samples.len()];
        padded.extend_from_slice(samples);
        return padded;
    }
    (0..count)
        .map(|index| {
            let run = (samples
                .get(index * samples.len() / count..(index + 1) * samples.len() / count))
            .unwrap_or_default();
            match mode {
                DownsampleMode::Average => run.iter().sum::<f32>() / run.len().max(1) as f32,
                DownsampleMode::Max => run.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn averaging_gives_the_mean_of_each_run() {
        let samples = [1.0, 3.0, 2.0, 4.0, 0.0, 6.0];
        assert_eq!(
            downsample(&samples, 3, DownsampleMode::Average),
            [2.0, 3.0, 3.0]
        );
    }

    #[test]
    fn the_max_keeps_the_peak_of_each_run() {
        let samples = [1.0, 3.0, 2.0, 4.0, 0.0, 6.0];
        assert_eq!(
            downsample(&samples, 3, DownsampleMode::Max),
            [3.0, 4.0, 6.0]
        );
    }

    /// Runs of 2 and 3 samples when 5 come down to 2: none is left out.
    #[test]
    fn every_sample_falls_in_a_run() {
        let samples = [1.0, 1.0, 4.0, 4.0, 4.0];
        assert_eq!(downsample(&samples, 2, DownsampleMode::Average), [1.0, 4.0]);
    }

    #[test]
    fn fewer_samples_than_asked_are_padded_with_zeros_at_the_front() {
        assert_eq!(
            downsample(&[1.0, 2.0], 4, DownsampleMode::Average),
            [0.0, 0.0, 1.0, 2.0]
        );
        assert_eq!(downsample(&[], 2, DownsampleMode::Max), [0.0, 0.0]);
    }
}
