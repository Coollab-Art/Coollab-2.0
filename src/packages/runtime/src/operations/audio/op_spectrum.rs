use super::op_fft::{fft_magnitudes, hann_window};
use crate::prelude::*;
use std::num::NonZeroU32;

/// The spectrum of the last samples of a column: the amplitude of each frequency bin from DC to
/// Nyquist, `sample_count / 2 + 1` of them, in F32, the `k`th at `k * sample_rate / sample_count`
/// hertz. `sample_count` is the largest power of two the column holds, at most
/// `max_sample_count`: a column shorter than that (a slower device's window) is never padded,
/// which would leave the signal under the tail of the window and read it low. Normalized so a
/// full-scale sine on a bin reads 1 there; its energy spreads over [`energy_spread_in_bins`]
/// bins, which [`OpBandAmplitude`] divides back out. Empty for an empty column.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSpectrum {
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
    pub max_sample_count: NonZeroU32,
}

impl Execute for OpSpectrum {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.samples)?;
        let samples = buffer.elements::<f32>()?;
        let sample_count = fft_length(samples.len(), self.max_sample_count);
        let amplitudes = match samples.get(samples.len() - sample_count..) {
            Some(window) if !window.is_empty() => {
                normalized(fft_magnitudes(ctx, window)?, sample_count)
            }
            _ => Vec::new(),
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

/// The largest power of two at most `available` and `max`: 0 when nothing is available.
fn fft_length(available: usize, max: NonZeroU32) -> usize {
    let length = available.min(max.get() as usize);
    match length.checked_ilog2() {
        Some(log) => 1 << log,
        None => 0,
    }
}

/// The magnitudes of a Hann-windowed FFT of `sample_count` samples as amplitudes: a sine of
/// amplitude 1 reads 1 on its bin, and so does a constant 1 on DC. The interior bins hold half
/// of a sine's energy, its other half mirrored past Nyquist; DC and Nyquist have no mirror.
pub(super) fn normalized(mut magnitudes: Vec<f32>, sample_count: usize) -> Vec<f32> {
    let (window_sum, _) = hann_sums(sample_count);
    if window_sum <= 0.0 {
        magnitudes.fill(0.0);
        return magnitudes;
    }
    let last = magnitudes.len().saturating_sub(1);
    for (bin, magnitude) in magnitudes.iter_mut().enumerate() {
        let mirrored = if bin == 0 || bin == last { 1.0 } else { 2.0 };
        *magnitude *= mirrored / window_sum;
    }
    magnitudes
}

/// Over how many bins a spectrum of `sample_count` samples ([`OpSpectrum`]) spreads a sine's
/// energy: the sum of the squared amplitudes of its bins is this times its amplitude squared.
pub(super) fn energy_spread_in_bins(sample_count: usize) -> f32 {
    let (sum, sum_of_squares) = hann_sums(sample_count);
    if sum <= 0.0 {
        return 1.0;
    }
    sample_count as f32 * sum_of_squares / (sum * sum)
}

/// The sum of the Hann window's weights over `sample_count` samples, and of their squares. The
/// closed forms of the symmetric window hold from 4 samples; below, the weights are summed.
fn hann_sums(sample_count: usize) -> (f32, f32) {
    if sample_count < 4 {
        return hann_window(sample_count).fold((0.0, 0.0), |(sum, squares), weight| {
            (sum + weight, squares + weight * weight)
        });
    }
    let intervals = (sample_count - 1) as f32;
    (intervals / 2.0, 3.0 * intervals / 8.0)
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
        let window: Vec<f32> = hann_window(samples.len()).collect();
        normalized(
            compute_fft_magnitude(samples, &window, &fft).unwrap(),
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
    fn a_constant_reads_its_value_on_dc() {
        let spectrum = spectrum_of(&[0.5; SAMPLE_COUNT]);
        assert!((spectrum[0] - 0.5).abs() < 1e-3, "{}", spectrum[0]);
    }

    #[test]
    fn the_hann_window_spreads_a_sine_over_one_and_a_half_bins() {
        assert!((energy_spread_in_bins(SAMPLE_COUNT) - 1.5).abs() < 1e-3);
    }

    /// The closed forms agree with the weights they stand for.
    #[test]
    fn the_closed_forms_match_the_summed_weights() {
        for sample_count in [4, 5, 64, 1000] {
            let (sum, squares) = (hann_window(sample_count))
                .fold((0.0, 0.0), |(sum, squares), weight| {
                    (sum + weight, squares + weight * weight)
                });
            let (closed_sum, closed_squares) = hann_sums(sample_count);
            assert!((sum - closed_sum).abs() < 1e-3, "{sample_count}");
            assert!((squares - closed_squares).abs() < 1e-3, "{sample_count}");
        }
    }

    /// At 16 kHz a 100 ms window holds 1600 samples: the spectrum reads the last 1024, never a
    /// window padded to 4096.
    #[test]
    fn the_fft_length_is_the_largest_power_of_two_the_column_holds() {
        let max = NonZeroU32::new(4096).unwrap();
        assert_eq!(fft_length(1600, max), 1024);
        assert_eq!(fft_length(4800, max), 4096);
        assert_eq!(fft_length(1, max), 1);
        assert_eq!(fft_length(0, max), 0);
    }
}
