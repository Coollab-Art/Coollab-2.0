use super::op_spectrum::equivalent_noise_bandwidth_in_bins;
use crate::prelude::*;
use slots::prelude::{NumberValue, Value};

/// How loud a band of frequencies of a spectrum is ([`OpSpectrum`]): the amplitude of a sine of
/// the same energy, so a full-scale sine inside the band reads 1, and the whole audible range
/// reads `sqrt(2)` times the samples' RMS. The band spans `width_in_octaves` around `center`,
/// geometrically: a width means the same musically at any center. A band narrower than a bin
/// reads the bin nearest its center.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpBandAmplitude {
    pub spectrum: InputPin<DtyBuffer<DtyNumber>>,
    pub sample_rate: InputPin<DtyFrequency>,
    pub center: InputPin<DtyFrequency>,
    pub width_in_octaves: InputPin<DtyNumber>,
}

impl Execute for OpBandAmplitude {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let band = Band {
            center_in_hertz: ctx.resolve(&self.center)?.0,
            width_in_octaves: ctx.resolve(&self.width_in_octaves)?.0,
        };
        let sample_rate_in_hertz = ctx.resolve(&self.sample_rate)?.0;
        let buffer = ctx.resolve(&self.spectrum)?;
        let amplitude = band_amplitude(buffer.elements::<f32>()?, sample_rate_in_hertz, band);
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Number(
            NumberValue(amplitude.into()),
        ))]))
    }
}

impl OpTraits for OpBandAmplitude {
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

#[derive(Debug, Clone, Copy)]
struct Band {
    center_in_hertz: f64,
    width_in_octaves: f64,
}

/// The amplitude of `band` in `spectrum`, a spectrum of `(len - 1) * 2` samples taken at
/// `sample_rate_in_hertz`, as [`OpBandAmplitude`] says.
fn band_amplitude(spectrum: &[f32], sample_rate_in_hertz: f64, band: Band) -> f32 {
    // DC is no frequency a band covers.
    let last_bin = spectrum.len().saturating_sub(1);
    if last_bin == 0 || sample_rate_in_hertz.is_nan() || sample_rate_in_hertz <= 0.0 {
        return 0.0;
    }
    let sample_count = last_bin * 2;
    let hertz_per_bin = sample_rate_in_hertz / sample_count as f64;
    let half_width = 2.0_f64.powf(band.width_in_octaves.abs() / 2.0);
    let bin_at = |frequency_in_hertz: f64| frequency_in_hertz / hertz_per_bin;
    let first = bin_at(band.center_in_hertz / half_width).ceil().max(1.0);
    let last = bin_at(band.center_in_hertz * half_width)
        .floor()
        .min(last_bin as f64);
    let bins = if first <= last {
        first as usize..=last as usize
    } else {
        let nearest = bin_at(band.center_in_hertz)
            .round()
            .max(1.0)
            .min(last_bin as f64) as usize;
        nearest..=nearest
    };
    let energy: f32 = (spectrum.get(bins).unwrap_or_default().iter())
        .map(|amplitude| amplitude * amplitude)
        .sum();
    (energy / equivalent_noise_bandwidth_in_bins(sample_count)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::super::op_spectrum::tests::{SAMPLE_RATE_IN_HERTZ, sine, spectrum_of};
    use super::*;

    const RATE: f64 = SAMPLE_RATE_IN_HERTZ as f64;

    /// The default Volume band: about 20 Hz to 20 kHz.
    const VOLUME: Band = Band {
        center_in_hertz: 632.0,
        width_in_octaves: 9.97,
    };

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02 * b.max(1e-3)
    }

    #[test]
    fn a_full_scale_sine_inside_the_band_reads_1_wherever_it_falls() {
        // On a bin, and between two.
        for frequency in [1171.875, 1180.0] {
            let amplitude = band_amplitude(&spectrum_of(&sine(frequency, 1.0)), RATE, VOLUME);
            assert!(close(amplitude, 1.0), "{frequency} Hz: {amplitude}");
        }
    }

    #[test]
    fn a_sine_outside_the_band_reads_almost_nothing() {
        let bass = Band {
            center_in_hertz: 70.0,
            width_in_octaves: 3.6,
        };
        let amplitude = band_amplitude(&spectrum_of(&sine(5000.0, 1.0)), RATE, bass);
        assert!(amplitude < 0.01, "{amplitude}");
    }

    #[test]
    fn silence_reads_0() {
        assert_eq!(
            band_amplitude(&spectrum_of(&[0.0; 4096]), RATE, VOLUME),
            0.0
        );
        assert_eq!(band_amplitude(&[], RATE, VOLUME), 0.0);
    }

    /// A band narrower than a bin still reads the bin at its center.
    #[test]
    fn a_band_narrower_than_a_bin_reads_its_nearest_bin() {
        let narrow = Band {
            center_in_hertz: 1171.875,
            width_in_octaves: 0.001,
        };
        let amplitude = band_amplitude(&spectrum_of(&sine(1171.875, 1.0)), RATE, narrow);
        assert!(amplitude > 0.5, "{amplitude}");
    }

    /// The Volume band reads `sqrt(2)` times the RMS of what it hears, a mix of sines inside
    /// the audible range.
    #[test]
    fn the_volume_band_reads_the_samples_rms() {
        let samples: Vec<f32> = (sine(220.0, 0.3).iter())
            .zip(sine(3000.0, 0.2))
            .map(|(low, high)| low + high)
            .collect();
        let rms = (samples.iter().map(|sample| sample * sample).sum::<f32>()
            / samples.len() as f32)
            .sqrt();
        let amplitude = band_amplitude(&spectrum_of(&samples), RATE, VOLUME);
        assert!(
            close(amplitude, rms * 2.0_f32.sqrt()),
            "{amplitude} vs {rms}"
        );
    }
}
