use super::op_spectrum::energy_spread_in_bins;
use crate::prelude::*;
use slots::prelude::{NumberValue, Value};
use utils::Clamped;

/// How loud a band of frequencies of a spectrum is ([`OpSpectrum`]): the amplitude of a sine of
/// the same energy, so a full-scale sine inside the band reads 1, and the whole audible range
/// reads `sqrt(2)` times the samples' RMS. The band spans `width_in_octaves` around `center`,
/// geometrically: a width means the same musically at any center. A band narrower than a bin
/// reads the amplitude of the bin nearest its center, when its center lies in the spectrum; a
/// band out of the spectrum (above Nyquist, at no positive frequency, or of no finite center)
/// reads 0.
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
    let last_bin = spectrum.len().saturating_sub(1);
    let center = band.center_in_hertz;
    if last_bin == 0
        || sample_rate_in_hertz.is_nan()
        || sample_rate_in_hertz <= 0.0
        || !center.is_finite()
    {
        return 0.0;
    }
    let sample_count = last_bin * 2;
    let hertz_per_bin = sample_rate_in_hertz / sample_count as f64;
    let nyquist = sample_rate_in_hertz / 2.0;
    let half_width = 2.0_f64.powf(band.width_in_octaves.abs() / 2.0);
    let (lowest, highest) = (center / half_width, center * half_width);
    if highest <= 0.0 || lowest > nyquist {
        return 0.0;
    }
    // DC is no frequency a band covers.
    let first = (lowest / hertz_per_bin).ceil().max(1.0);
    let last = (highest / hertz_per_bin).floor().min(last_bin as f64);
    if first <= last {
        let energy: f32 = (spectrum.get(first as usize..=last as usize))
            .unwrap_or_default()
            .iter()
            .map(|amplitude| amplitude * amplitude)
            .sum();
        return (energy / energy_spread_in_bins(sample_count)).sqrt();
    }
    if center <= 0.0 || center > nyquist {
        return 0.0;
    }
    let nearest = (center / hertz_per_bin)
        .round()
        .clamped(1.0, last_bin as f64) as usize;
    spectrum.get(nearest).copied().unwrap_or(0.0)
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

    /// A band between two bins, covering neither, reads the amplitude of the nearest: a sine on
    /// it reads 1.
    #[test]
    fn a_band_narrower_than_a_bin_reads_its_nearest_bin() {
        let narrow = Band {
            center_in_hertz: 1175.0,
            width_in_octaves: 0.001,
        };
        let amplitude = band_amplitude(&spectrum_of(&sine(1171.875, 1.0)), RATE, narrow);
        assert!(close(amplitude, 1.0), "{amplitude}");
    }

    #[test]
    fn a_band_above_nyquist_reads_0() {
        let above = Band {
            center_in_hertz: 30_000.0,
            width_in_octaves: 0.5,
        };
        let amplitude = band_amplitude(&spectrum_of(&sine(23_000.0, 1.0)), RATE, above);
        assert_eq!(amplitude, 0.0);
    }

    #[test]
    fn a_band_of_no_finite_center_reads_0() {
        let spectrum = spectrum_of(&sine(1000.0, 1.0));
        for center_in_hertz in [f64::NAN, f64::INFINITY] {
            let band = Band {
                center_in_hertz,
                ..VOLUME
            };
            assert_eq!(band_amplitude(&spectrum, RATE, band), 0.0);
        }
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
