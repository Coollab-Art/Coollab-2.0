use super::op_fft::{fft_magnitudes, hann_window};
use super::op_last_samples::last_samples;
use crate::prelude::*;

/// The spectrum of the last `sample_count` of a column of samples, silence before its first: the
/// amplitude of each frequency bin from DC to Nyquist, `sample_count / 2 + 1` of them, in F32,
/// the `k`th at `k * sample_rate / sample_count` hertz. Normalized so a full-scale sine on a bin
/// reads 1 there; its energy spreads over the window's equivalent noise bandwidth
/// ([`equivalent_noise_bandwidth_in_bins`]), which [`OpBandAmplitude`] divides back out.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSpectrum {
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
    pub sample_count: u32,
}

impl Execute for OpSpectrum {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.samples)?;
        let window = last_samples(buffer.elements::<f32>()?, self.sample_count as usize);
        let amplitudes = if window.is_empty() {
            Vec::new()
        } else {
            let magnitudes = fft_magnitudes(ctx, &window)?;
            normalized(&magnitudes, window.len())
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), amplitudes),
        )]))
    }
}

impl OpTraits for OpSpectrum {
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

/// The magnitudes of a Hann-windowed FFT of `sample_count` samples as amplitudes: a sine of
/// amplitude 1 reads 1 on its bin.
pub(super) fn normalized(magnitudes: &[f32], sample_count: usize) -> Vec<f32> {
    let window_sum: f32 = hann_window(sample_count).sum();
    if window_sum <= 0.0 {
        return vec![0.0; magnitudes.len()];
    }
    (magnitudes.iter())
        .map(|magnitude| magnitude * 2.0 / window_sum)
        .collect()
}

/// Over how many bins the Hann window of `sample_count` samples spreads a sine's energy: the sum
/// of the squared amplitudes of its bins is this times its amplitude squared.
pub(super) fn equivalent_noise_bandwidth_in_bins(sample_count: usize) -> f32 {
    let (sum, sum_of_squares) = hann_window(sample_count)
        .fold((0.0, 0.0), |(sum, squares), weight| {
            (sum + weight, squares + weight * weight)
        });
    if sum <= 0.0 {
        return 1.0;
    }
    sample_count as f32 * sum_of_squares / (sum * sum)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::op_fft::compute_fft_magnitude;
    use super::*;
    use realfft::RealFftPlanner;

    pub(in super::super) const SAMPLE_COUNT: usize = 4096;
    pub(in super::super) const SAMPLE_RATE_IN_HERTZ: f32 = 48_000.0;

    /// A sine of `amplitude` at `frequency_in_hertz`, over the window.
    pub(in super::super) fn sine(frequency_in_hertz: f32, amplitude: f32) -> Vec<f32> {
        (0..SAMPLE_COUNT)
            .map(|index| {
                let time = index as f32 / SAMPLE_RATE_IN_HERTZ;
                amplitude * (std::f32::consts::TAU * frequency_in_hertz * time).sin()
            })
            .collect()
    }

    pub(in super::super) fn spectrum_of(samples: &[f32]) -> Vec<f32> {
        let fft = RealFftPlanner::new().plan_fft_forward(samples.len());
        normalized(
            &compute_fft_magnitude(samples, &fft).unwrap(),
            samples.len(),
        )
    }

    #[test]
    fn a_full_scale_sine_on_a_bin_reads_1_there() {
        let bin = 100;
        let frequency = bin as f32 * SAMPLE_RATE_IN_HERTZ / SAMPLE_COUNT as f32;
        let spectrum = spectrum_of(&sine(frequency, 1.0));
        assert_eq!(spectrum.len(), SAMPLE_COUNT / 2 + 1);
        assert!((spectrum[bin] - 1.0).abs() < 1e-3, "{}", spectrum[bin]);
    }

    #[test]
    fn the_hann_window_spreads_a_sine_over_one_and_a_half_bins() {
        assert!((equivalent_noise_bandwidth_in_bins(SAMPLE_COUNT) - 1.5).abs() < 1e-3);
    }
}
